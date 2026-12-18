# rift-shell README demo: a quick reel of the library, decks,
# import/export and analysis. Record with demo/record.sh.

Output target/demo/demo.gif

Require ./target/release/rift-shell

Set Shell bash
Set FontSize 16
Set Width 1400
Set Height 820
Set Padding 16
Set TypingSpeed 45ms
Set Theme "Catppuccin Mocha"
Set CursorBlink false

# Off camera: the app runs in target/demo/work (where exports land) with a
# fresh database, the card data and two decks. "Jinx Aggro.txt" waits in the
# work folder to be imported on camera.
Hide
Type 'cd target/demo/work && HOME="$PWD/../home" XDG_DATA_HOME= RIFT_GRAPHICS=off ../../release/rift-shell'
Enter
Sleep 1s
Type ":importcards ../../../data/cards.json"
Enter
Sleep 4s
Type ":import ../../../demo/decks/Ahri Tempo.txt"
Enter
Sleep 500ms
Type ":import ../../../demo/decks/Vex Control.txt"
Enter
Sleep 500ms
Type ":e Ahri Tempo"
Enter
Sleep 500ms
Type "!"
Sleep 1s
Show

# ── Library: every card, art, search as you type ──────────────────────
Sleep 1.2s
Ctrl+D
Sleep 500ms
Ctrl+D
Sleep 700ms
Type@110ms "/ahri"
Sleep 600ms
Enter
Sleep 900ms
Type "j"
Sleep 900ms
Type "K"
Sleep 1.8s
Escape
Sleep 400ms
Type "f"
Sleep 1.4s
Escape
Sleep 400ms

# ── Decks: pick one, preview it ───────────────────────────────────────
Type "@"
Sleep 1.4s
Type "k"
Sleep 1.6s

# ── Import a decklist ─────────────────────────────────────────────────
Type "i"
Sleep 1.2s
Type "j"
Sleep 600ms
Enter
Sleep 1.2s
Type "k"
Sleep 1.4s

# ── Export it as a shareable image ────────────────────────────────────
Type "e"
Sleep 1.2s
Type "jj"
Sleep 600ms
Enter
Sleep 3s

# ── Analysis: curves by domain, opening-hand odds, sample hands ──────
Enter
Sleep 900ms
Type "#"
Sleep 2s
Type "d"
Sleep 1.4s
Type "d"
Sleep 1.4s
Type "d"
Sleep 2s

Hide
Type "ZZ"
