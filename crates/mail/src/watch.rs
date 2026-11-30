//! Keeps an IMAP IDLE connection open on the inbox and calls back when
//! the server says something changed. The callback usually queues a sync.
//! POP3 has no push, so for a POP3 account this calls back every
//! [`POP3_POLL`] instead.
//!
//! Servers drop idle connections after about 30 minutes, so this re-enters
//! IDLE every [`IDLE_REFRESH`]. On any error it reconnects with a growing
//! delay. If the server has no IDLE support it returns, and the app's
//! regular timed sync covers that account.

use std::sync::Arc;
use std::time::Duration;

use async_imap::extensions::idle::IdleResponse;
use ps_core::{MailAccount, Protocol};
use ps_vault::Vault;
use tokio::sync::watch;

use crate::{imap, load_password, sync::INBOX};

pub const IDLE_REFRESH: Duration = Duration::from_secs(25 * 60);
/// How often a POP3 inbox is checked.
pub const POP3_POLL: Duration = Duration::from_secs(3 * 60);

/// Delay before reconnecting after `failures` errors in a row: 15s, 30s,
/// 60s, ... up to 15 minutes.
pub fn reconnect_delay(failures: u32) -> Duration {
    let secs = 15u64.saturating_mul(1 << failures.saturating_sub(1).min(6));
    Duration::from_secs(secs.min(15 * 60))
}

enum Outcome {
    Shutdown,
    NoIdle,
    Error(String),
}

/// Runs until `shutdown` flips to true or its sender drops.
pub async fn watch_inbox<F>(
    account: MailAccount,
    vault: Arc<dyn Vault>,
    on_change: F,
    mut shutdown: watch::Receiver<bool>,
) where
    F: Fn() + Send + Sync,
{
    if account.incoming_protocol == Protocol::Pop3 {
        return poll(on_change, shutdown).await;
    }
    let mut failures = 0u32;
    loop {
        if *shutdown.borrow() {
            return;
        }
        match session(&account, &vault, &on_change, &mut shutdown, &mut failures).await {
            Outcome::Shutdown => return,
            Outcome::NoIdle => {
                tracing::info!(account = %account.address, "server has no IDLE, using timed sync only");
                return;
            }
            Outcome::Error(e) => {
                failures += 1;
                let wait = reconnect_delay(failures);
                tracing::warn!(account = %account.address, error = %e, ?wait, "inbox watch dropped, reconnecting");
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    r = shutdown.changed() => if r.is_err() || *shutdown.borrow() { return },
                }
            }
        }
    }
}

/// Calls back now and then every [`POP3_POLL`] until shutdown.
async fn poll<F: Fn()>(on_change: F, mut shutdown: watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        on_change();
        tokio::select! {
            _ = tokio::time::sleep(POP3_POLL) => {}
            r = shutdown.changed() => if r.is_err() || *shutdown.borrow() { return },
        }
    }
}

async fn session<F: Fn()>(
    account: &MailAccount,
    vault: &Arc<dyn Vault>,
    on_change: &F,
    shutdown: &mut watch::Receiver<bool>,
    failures: &mut u32,
) -> Outcome {
    let password = match load_password(vault.clone(), account).await {
        Ok(p) => p,
        Err(e) => return Outcome::Error(e.to_string()),
    };
    let mut s = match imap::connect(account, &password).await {
        Ok(s) => s,
        Err(e) => return Outcome::Error(e.to_string()),
    };
    match s.capabilities().await {
        Ok(caps) if !caps.has_str("IDLE") => return Outcome::NoIdle,
        Ok(_) => {}
        Err(e) => return Outcome::Error(e.to_string()),
    }
    if let Err(e) = s.examine(INBOX).await {
        return Outcome::Error(e.to_string());
    }
    // Catch up on anything that arrived while disconnected.
    on_change();

    loop {
        let mut idle = s.idle();
        if let Err(e) = idle.init().await {
            return Outcome::Error(e.to_string());
        }
        *failures = 0;
        let (wait, stop) = idle.wait_with_timeout(IDLE_REFRESH);
        let res = tokio::select! {
            r = wait => r,
            r = shutdown.changed() => {
                if r.is_err() || *shutdown.borrow() {
                    drop(stop);
                    return Outcome::Shutdown;
                }
                Ok(IdleResponse::ManualInterrupt)
            }
        };
        drop(stop);
        let changed = match res {
            Ok(IdleResponse::NewData(_)) => true,
            Ok(IdleResponse::Timeout | IdleResponse::ManualInterrupt) => false,
            Err(e) => return Outcome::Error(e.to_string()),
        };
        s = match tokio::time::timeout(crate::NETWORK_TIMEOUT, idle.done()).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => return Outcome::Error(e.to_string()),
            Err(_) => return Outcome::Error("server did not end IDLE in time".into()),
        };
        if changed {
            on_change();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn pop3_accounts_poll_until_shutdown() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = watch::channel(false);
        let c = calls.clone();
        let task = tokio::spawn(poll(
            move || {
                c.fetch_add(1, Ordering::SeqCst);
            },
            rx,
        ));
        tokio::time::sleep(POP3_POLL * 2 + Duration::from_secs(1)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        tx.send(true).unwrap();
        task.await.unwrap();
    }

    #[test]
    fn reconnect_delay_grows_and_caps() {
        assert_eq!(reconnect_delay(1), Duration::from_secs(15));
        assert_eq!(reconnect_delay(2), Duration::from_secs(30));
        assert_eq!(reconnect_delay(20), Duration::from_secs(900));
    }
}
