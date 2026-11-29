// sqlx embeds the migration files at compile time. Rebuild when a migration
// is added, not only when an existing one changes.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
