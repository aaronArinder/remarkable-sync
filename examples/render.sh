#!/bin/sh
# Draws each example's wiki.pdf against a pretend tablet. Needs remarkable-sync.
# The documents, commits and requests shown are invented here.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
sync=${REMARKABLE_SYNC:-remarkable-sync}
item() { # id type name parent
  printf '{"type":"%s","visibleName":"%s","parent":"%s","createdTime":"1767225600000"}' "$2" "$3" "$4" > store/"$1".metadata
}
for name in web-app job-search household; do
  work=$(mktemp -d)
  cd "$work"
  mkdir store sync
  folder=$(sed -n 's/^folder: agents\///p' "$here/$name/config.yaml")
  item 00000000-0000-4000-8000-000000000001 CollectionType agents ""
  item 00000000-0000-4000-8000-000000000002 CollectionType "$folder" 00000000-0000-4000-8000-000000000001
  # The same config, pointed at the pretend tablet.
  sed -e '/^host:/d' -e '/^key:/d' -e '/^repo:/d' -e '/^on_notes:/d' -e 's/^dir:.*/dir: sync/' \
      -e 's/^quiet_minutes:.*/quiet_minutes: 0/' "$here/$name/config.yaml" > config.yaml
  echo 'local_root: store' >> config.yaml
  case $name in
    web-app) docs="sign-in-options release-notes-draft"; asked="Add dark mode to the settings page"; reply="Sent you two mock-ups to choose from";;
    job-search) docs="shortlist-week-3"; asked="Find the hiring manager's talk about their platform"; reply="Summary sent, two pages";;
    household) docs="gutter-quotes"; asked="Add a smoke alarm battery to the shopping list"; reply="Added";;
  esac
  cp "$here/$name/wiki.md" sync/
  mkdir -p sync/requests/1767225600000
  printf '{"received":"1767225600000","status":"done","reply":"%s"}' "$reply" > sync/requests/1767225600000/request.json
  printf '## page-001\n%s\n' "$asked" > sync/requests/1767225600000/answer.md
  if [ "$name" = web-app ]; then
    git init -q repo
    for message in "Add the setup checklist" "Say what to do in error messages" "Test restoring a backup"; do
      git -C repo -c user.name=Example -c user.email=example@example.com -c commit.gpgsign=false commit -q --allow-empty -m "$message"
    done
    echo 'repo: repo' >> config.yaml
  fi
  for doc in $docs; do
    printf '%%PDF-1.4 placeholder' > "$doc.pdf"
    "$sync" --config config.yaml ask "$doc.pdf" >/dev/null
  done
  "$sync" --config config.yaml sync >/dev/null
  "$sync" --config config.yaml sync >/dev/null
  id=$(sed -n 's/.*"wiki.pdf": *"\([^"]*\)".*/\1/p' sync/.state.json)
  cp "store/$id.pdf" "$here/$name/wiki.pdf"
  echo "drew $name/wiki.pdf"
  cd "$here"
  rm -rf "$work"
done
