// Drawn by remarkable-sync from data.json. Always four pages, so it can be replaced in place.
#let d = json("data.json")
#set page(width: 157mm, height: 210mm, margin: 13mm)
#set text(size: 11pt)
#let sheet(body) = block(height: 100%, width: 100%, clip: true, breakable: false, body)
#let small(body) = text(size: 9pt, fill: luma(90), body)
#let heading(body) = block(above: 14pt, below: 8pt, text(size: 13pt, weight: "bold", body))
#let decisions = d.sections.filter(s => lower(s.title).starts-with("decision") or lower(s.title).starts-with("priorit"))
#let rest = d.sections.filter(s => s not in decisions)

// The front page keeps room to write at its foot, however long the lists are.
#sheet[
  #grid(rows: (1fr, auto), row-gutter: 8pt,
    block(height: 100%, width: 100%, clip: true)[
  #text(size: 18pt, weight: "bold", d.project) #h(1fr) #small[as of #d.drawn]
  #for s in decisions [
    #heading(s.title)
    #list(..s.items)
  ]
  #heading[Unanswered documents (#d.waiting.len())]
  #if d.waiting.len() == 0 [Nothing.]
  #for w in d.waiting.slice(0, calc.min(14, d.waiting.len())) [
    #block(spacing: 6pt)[#w.name #h(1fr) #small(w.sent)]
  ]
  #if d.waiting.len() > 14 [#small[and #(d.waiting.len() - 14) newer]]
    ],
    [
      #heading[Requests]
      #small[Write here, or on the requests page.]
      #for _ in range(3) { v(22pt); line(length: 100%, stroke: 0.5pt + luma(150)) }
    ])
]
#pagebreak()
#sheet[
  #small[Status notes last written #d.notes_updated]
  #for s in rest [
    #heading(s.title)
    #list(..s.items)
  ]
  #if d.commits.len() > 0 [
    #heading[Latest commits]
    #list(..d.commits)
  ]
]
#pagebreak()
#sheet[
  #heading[Requests]
  #small[Write below. It is read a few minutes after you stop.]
  #for _ in range(7) { v(22pt); line(length: 100%, stroke: 0.5pt + luma(150)) }
  #if d.requests.len() > 0 [
    #heading[Earlier]
    #for r in d.requests [
      #block(spacing: 8pt)[#small[#r.when · #if r.done [done] else [received]] \ #r.text
        #if r.reply != "" [ \ → #r.reply]]
    ]
  ]
]
#pagebreak()
#sheet[
  #heading[What is in this project's folder]
  #set text(size: 9.5pt)
  #if d.layout.len() == 0 [Not described. Add `layout:` to the config.]
  #for l in d.layout [
    #block(spacing: 8pt)[*#l.path* \ #l.purpose]
  ]
]
