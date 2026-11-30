// Quote and invoice layout, after the company's own quote form.
//
// All values come from data.json and are shown as plain text: nothing in
// the data is ever run as Typst code. Amounts arrive already formatted by
// Rust, which also computed them.

#let d = json("data.json")

#set document(title: d.title)
#set page(
  paper: "a4",
  margin: (x: 1.25cm, top: 1.1cm, bottom: 1.9cm),
  footer: context {
    set text(font: d.serif, size: 9pt, weight: "bold")
    grid(
      columns: (1fr, auto, 1fr),
      [],
      [Page #counter(page).display() of #counter(page).final().first()],
      align(right, d.footer),
    )
  },
)
#set text(font: d.serif, size: 11pt, lang: "en")
#set par(leading: 0.42em, spacing: 0.6em)

#let lines(xs) = xs.map(x => [#x]).join(linebreak())

// Company band with the logo on the right.
#block(width: 100%, fill: rgb("#ffffcc"), inset: (x: 0.45cm, top: 0.75cm, bottom: 0.45cm), below: 0pt)[
  #grid(
    columns: (1fr, auto),
    align: (left + top, right + horizon),
    [
      #text(size: 12.5pt, weight: "bold", d.company.name)
      #if d.company.lines.len() > 0 [ \ #lines(d.company.lines) ]
    ],
    if d.logo != none { image(d.logo, height: 1.55cm) },
  )
]
#line(length: 100%, stroke: 2.4pt)

#v(0.25cm)
#pad(left: 0.3cm)[
  #grid(
    columns: (2.2cm, 1fr),
    text(weight: "bold")[Date :],
    [#d.date.day#super(d.date.suffix) #d.date.rest],
  )
  #v(0.35cm)
  #grid(
    columns: (10.5cm, 1fr),
    // Customer
    grid(
      columns: (2.2cm, 1fr),
      row-gutter: 0.9em,
      text(weight: "bold")[To :],
      [#d.customer.name #if d.customer.lines.len() > 0 [ \ #lines(d.customer.lines) ]],
      ..if d.attn != "" { (text(weight: "bold")[Attn :], d.attn) } else { () },
    ),
    // Details
    grid(
      columns: (4.2cm, 1fr),
      row-gutter: 0.42em,
      ..d.details.map(r => (text(weight: "bold")[#r.label :], r.value)).flatten(),
    ),
  )
]

#v(0.55cm)
#if d.intro != "" { text(weight: "bold", d.intro) }
#v(0.25cm)

#set text(font: d.sans)
#table(
  columns: (2.35cm, 1fr, 0.95cm, 0.95cm, 2.45cm, 2.75cm),
  stroke: 0.6pt + black,
  inset: (x: 4pt, y: 7pt),
  align: (col, row) => if col == 1 and row > 0 { left + horizon } else { center + horizon },
  fill: (col, row) => if row == 0 { rgb("#c0c0c0") },
  table.header(
    ..d.headers.map(h => text(size: 6.5pt, weight: "bold", lines(h))),
  ),
  ..d.rows
    .map(r => (r.part_no, r.description, r.qty, r.uom, r.unit, r.ext).map(x => text(size: 10pt, x)))
    .flatten(),
)

#if d.totals.len() > 0 {
  align(right, grid(
    columns: (auto, 2.75cm),
    inset: (x: 4pt, y: 5pt),
    align: (right, center),
    ..d.totals.map(t => (
      text(size: 10pt, weight: if t.strong { "bold" } else { "regular" }, t.label),
      text(size: 10pt, weight: if t.strong { "bold" } else { "regular" }, t.value),
    )).flatten(),
  ))
}

#if d.notes != "" {
  v(0.5cm)
  set text(font: d.serif, size: 10pt)
  text(weight: "bold")[Notes]
  linebreak()
  lines(d.notes.split("\n"))
}
