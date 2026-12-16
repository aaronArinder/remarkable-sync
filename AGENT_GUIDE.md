# Asking a person through their reMarkable

`remarkable-sync` reaches a person's reMarkable tablet. You send a PDF, they
write on it, and you read what they wrote. A background job does the syncing, so
you only need `ask` and `answer`.

## Ask

1. Make a PDF that stands on its own: what you need decided, the context to
   decide it, the choices, and blank space to write.
2. Give it a new, descriptive name, such as `cluster-design-00.pdf`. A name
   can only be used once, so a revised question needs a new name.
3. Run `remarkable-sync ask cluster-design-00.pdf`.

Sending restarts the tablet's screen, so send only what is worth their time. It
waits while they are writing and while the tablet is asleep.

## Wait

They answer by moving the document into the done folder on the tablet. That can take hours
or days, and may never happen. No answer is not approval.

Run `remarkable-sync answer 2026-01-31-release-date.pdf`. It exits 2 while there
is no answer, or add `--wait` to block until there is one. It prints the notes
directory, then the transcription if there is one.

## React

- `answer.md` is a machine transcription. The `page-NNN.png` files are the
  original: check them before relying on the answer.
- If it is unclear or does not answer the question, send a new document asking.
- An answer covers what your document asked, and nothing more.
- If they edit a finished document, the directory is rewritten. Read it again.
- A document returned with no handwriting produces nothing.

## The directory

A config may describe what is in its directory and what is expected of whoever
works there. Run `remarkable-sync --config FILE layout` and follow it.
