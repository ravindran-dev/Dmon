#!/bin/bash
# Falling petals for the Dmon Lock (hyprlock cannot animate shapes, but a label
# can refresh every ~125 ms). Prints a COLSxROWS monospace grid of spaces with
# a few petals in it; position is computed from the wall clock, so each call
# is stateless and cheap (one awk, no files).
COLS=${1:-150} ROWS=${2:-38}
exec awk -v t="${EPOCHREALTIME:-0}" -v C="$COLS" -v R="$ROWS" 'BEGIN {
  n = 24
  for (i = 0; i < n; i++) {
    per = 9 + (i * 7) % 11 + (i % 3) * 0.5          # seconds to cross the screen
    ph  = ((i * 0.6180339) % 1)                       # golden-ratio phase spread
    p   = (t / per + ph) % 1
    row = int(p * (R + 2)) - 1
    x0  = (i * 37 % C) * 1.0
    col = int(x0 + C * 0.2 - p * C * 0.3) % C
    if (col < 0) col += C
    if (row < 0 || row >= R) continue
    g = (i % 3 == 0) ? "❀" : "✿"
    k = (i % 3 == 0) ? "#F2A7A0" : "#E5575F"
    cell[row, col] = "<span foreground=\"" k "\">" g "</span>"
  }
  for (r = 0; r < R; r++) {
    line = ""
    for (c = 0; c < C; c++) line = line ((r, c) in cell ? cell[r, c] : " ")
    printf "%s%s", line, (r < R - 1 ? "\n" : "")
  }
}'
