# statusline

A fast status line for [Claude Code](https://docs.claude.com/en/docs/claude-code), written in Rust.

```
D:\project | Opus | Context: 12.3k / 200.0k (6%) | Session: 40%/50% (resets 17:19, 2h 29m left) | Week: 20%/43% (resets Fri 18 Dec 14:49)
```

`Session` and `Week` show `used%/elapsed%`: the share of the rate limit used and the share of the window (5 hours / 7 days) that has passed.

## Install

```
scoop bucket add personal https://github.com/rendicahya/scoop-bucket
scoop install statusline
```

Then add to `~/.claude/settings.json`:

```json
"statusLine": {
  "type": "command",
  "command": "C:/Users/<you>/scoop/shims/statusline.exe",
  "refreshInterval": 10
}
```

## Build

```
cargo build --release
```
