# Example wikis

A wiki is a four-page document that stays in a project's folder on the tablet:
what is waiting on you, what is going on, and lines to write requests on. All
names, work and requests here are made up.

| Example | For | Files |
|---|---|---|
| [web-app](web-app/) | A software project, with its latest commits | [config](web-app/config.yaml), [wiki.md](web-app/wiki.md), [drawn](web-app/wiki.pdf) |
| [job-search](job-search/) | Reviewing postings and drafts on paper | [config](job-search/config.yaml), [wiki.md](job-search/wiki.md), [drawn](job-search/wiki.pdf) |
| [household](household/) | Something that is not code | [config](household/config.yaml), [wiki.md](household/wiki.md), [drawn](household/wiki.pdf) |

## Use one

1. Copy its `config.yaml`; set `host`, `key`, `folder`, `dir` and, if wanted, `repo`.
   Create the folder on the tablet.
2. Run `remarkable-sync --config FILE wiki`, then write the printed `wiki.md`.
3. Sync with `remarkable-sync --config FILE sync --watch`, or link the config into
   `~/.config/remarkable-sync/watch.d` and run `remarkable-sync watch`.
4. In the project's agents file: "Run `remarkable-sync --config FILE layout` and
   follow it."

`on_notes: ./react.sh` expects the script from this repository beside the config.

`./render.sh` redraws the PDFs after the page design changes.
