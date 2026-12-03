# Rules

Behavior the app must keep, learned from corrections. Add one with
`rust-anything rules --add`.

- A failed parse is an error, never an empty list.
- Related never includes the current gallery.
- Page URLs come from the `g_th` JSON, not from guessing thumbnail names.
