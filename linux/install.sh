#!/bin/sh
# Adds baucord to the applications menu, for this user only: the menu
# entry and its icon go under ~/.local/share. The app stays in this
# folder, so run this again if you move it. `./install.sh --remove`
# takes both away.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
entry="$data/applications/baucord.desktop"

refresh() {
    # Neither is there on every desktop, and neither is needed.
    update-desktop-database "$data/applications" 2>/dev/null || true
    gtk-update-icon-cache -qtf "$data/icons/hicolor" 2>/dev/null || true
}

if [ "${1:-}" = "--remove" ]; then
    rm -f "$entry"
    for icon in "$here"/icons/hicolor/*/apps/baucord.png; do
        rm -f "$data/icons/${icon#"$here"/icons/}"
    done
    refresh
    echo "Removed baucord from the menu."
    exit 0
fi

if [ ! -x "$here/baucord" ]; then
    echo "baucord is not in $here. Unzip the whole package and run this from there." >&2
    exit 1
fi

for icon in "$here"/icons/hicolor/*/apps/baucord.png; do
    to="$data/icons/${icon#"$here"/icons/}"
    mkdir -p "$(dirname "$to")"
    cp "$icon" "$to"
done

mkdir -p "$data/applications"
# The path is quoted as the desktop entry format asks: inside double
# quotes, with a backslash before the characters it reserves, and that
# backslash doubled, because the value is read as a string first.
path=$(printf '%s' "$here/baucord" | sed -e 's/[\\"`$]/\\\\&/g' -e 's/%/%%/g')
while IFS= read -r line; do
    case $line in
        Exec=*) printf 'Exec="%s"\n' "$path" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < "$here/baucord.desktop" > "$entry"

refresh
echo "Added baucord to the menu."
