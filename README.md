# remarkable-sync

I use a reMarkable as an IDE. It's super nice, keeps the head clear and undistracted, and makes it easier to focus on the right stuff. Big fan of calm technology.

Lets agents ask you things on a reMarkable 2. An agent sends a PDF to your
tablet, you write on it, and the agent reads your handwriting.

1. The agent runs `remarkable-sync ask question.pdf`.
2. The PDF appears in a folder on the tablet (`agents` by default).
3. You write on it and move it into the `done` subfolder.
4. The annotated pages are rendered to PNG on your computer, and optionally
   transcribed.
5. The agent runs `remarkable-sync answer question.pdf`.

It talks to the tablet over SSH.

## Requirements

- A reMarkable 2 on the same network. It must be awake to sync. This probably works for other versions of the reMarkable, but it hasn't been tested
- [Nix](https://nixos.org/download) with flakes enabled. Developed on macOS
  (Intel); other platforms in `flake.nix` are untested.
- Optional, for transcription: [Claude Code](https://claude.com/claude-code),
  signed in.

## Install

From a clone of this repository:

    nix profile install .

## Set up

**1. Give your computer SSH access to the tablet.** The tablet shows its IP
address and root password under Settings > Help > Copyrights and licenses.

    ssh-keygen -t ed25519 -f ~/.ssh/remarkable
    ssh-copy-id -i ~/.ssh/remarkable.pub root@TABLET_IP

With an empty passphrase the sync can run unattended, but anyone who can read
the key file gets root on the tablet.

**2. Write the config.**

    mkdir -p ~/.config/remarkable-sync
    cp sync.example.yaml ~/.config/remarkable-sync/config.yaml
    cp react.sh ~/.config/remarkable-sync/    # only for transcription

Set `host`, and uncomment `on_notes` if you want transcription.

**3. Back up the tablet.** This tool writes into the tablet's document store,
which is not an official interface.

    scp -i ~/.ssh/remarkable -r root@TABLET_IP:.local/share/remarkable/xochitl ./remarkable-backup

**4. Sync.**

    remarkable-sync sync --dry-run   # list, change nothing
    remarkable-sync sync             # once
    remarkable-sync sync --watch     # keep running

To keep it running in the background, run `remarkable-sync sync --watch` under
launchd, systemd or similar.

## Use it with an agent

Tell the agent:

> Run `remarkable-sync help`, and use it when you need a decision from me.

`help` prints the commands and [the guide for agents](AGENT_GUIDE.md).

## Configuration

The config is `--config FILE`, else `$REMARKABLE_SYNC_CONFIG`, else
`~/.config/remarkable-sync/config.yaml`. Relative paths in it start at its
directory.

| Key | Default | Meaning |
|---|---|---|
| `host` | required | SSH destination of the tablet |
| `key` | required | SSH private key |
| `folder` | required | Folder on the tablet |
| `dir` | required | Local directory for `outbox/` and `notes/` |
| `on_notes` | none | Program run with each answer's notes directory |
| `env` | none | Extra environment variables for `on_notes` |
| `done_folder` | `done` | Subfolder that marks a document as answered |
| `interval_seconds` | `60` | Time between syncs with `--watch` |
| `quiet_minutes` | `5` | Hold uploads until no ink was saved this long |
| `local_root` | none | Use a copy of the document store instead of a tablet (testing) |

## Answers

Each answer is a directory, `<dir>/notes/<document id>/`, with `page-NNN.png`
(annotated pages only) and `manifest.json`, whose `source` is the name that was
asked. `on_notes` runs again on the next sync if it fails.

The included `react.sh` sends the page images, including the printed content, to
Claude and writes a transcription to `answer.md`. With `on_notes` set, `answer`
waits for that file.

## Limits

- Sending a document or creating a folder restarts the tablet's interface.
  Uploads wait while ink is recent, but reading without writing does not hold
  them.
- Typed text and text-snapped highlights are not rendered. Stroke width and
  colour are approximate. Handwriting on blank pages is lightly tested.
- A document name can only be used once.
- Nothing on the tablet is overwritten or deleted. An interrupted upload can
  leave an `.incoming-<id>` directory there.

## Development

    nix develop -c cargo build
    nix develop -c cargo test

The tests need no tablet: they run against temporary directories, with stand-ins
for `ssh` and `claude`. To try changes by hand, point `local_root` at a copy of
the document store.

## License

[MIT](LICENSE)
