# tools/

Manual test scripts for the `input-action` rate limiter. Both inject **synthetic OS
input** that passes through the same low-level hooks `rdev` listens on, so the plugin
treats it exactly like real hardware input — which is also why the rate cap matters
(a real cheater can inject the same way; the current code does not check the
`LLMHF_INJECTED` flag).

| Script | Simulates | Lands where |
|--------|-----------|-------------|
| `click-spammer.ps1` | mouse left-clicks (`mouse_event`, `WH_MOUSE_LL`) | at the current cursor position |
| `key-spammer.ps1` | key presses (`keybd_event`, `WH_KEYBOARD_LL`) | in the **focused** window |

## Prerequisites

Run the game so the plugin hook is live and its stderr is visible:

```powershell
npm run tauri dev
```

The plugin prints one line per admitted event and one per dropped click (the
`TODO(debug-log)` `eprintln!` lines). Watch that terminal to read results.

## Usage

```powershell
# from this folder, in a second terminal:
.\click-spammer.ps1 -Clicks 100          # 100 clicks flat-out (well over 15/s)
.\key-spammer.ps1   -Presses 100         # 100 'a' presses flat-out
.\key-spammer.ps1   -Key j -Presses 300  # pick a different key
.\click-spammer.ps1 -Clicks 60 -DelayMs 16   # paced ~60/s
```

Each script prints the send rate, then you count in the `tauri dev` stderr:

- `[deskguards-input] emit input-action ...` — **accepted**
- `[deskguards-input] mouse click dropped by rate limiter` — **blocked** (clicks only)

**Expected with the fix:** flat-out input caps accepted events near
`max_keys_per_second` (default 15) per second. A pre-fix build accepts everything.

## Gotchas

- **Clicks** land at the cursor position — park the mouse over the overlay or an empty
  desktop area so you don't hit real UI.
- **Keys** go to the focused window — focus an empty Notepad first; the global hook still
  sees every key regardless of focus.
- Each key "press" must be a full **DOWN + UP** pair. The plugin suppresses key-repeat by
  tracking held keys, so repeated KEYDOWNs without a KEYUP emit only once. Both scripts
  already send down+up per iteration.

## Shared-budget test

Keys and clicks share **one** limiter budget. Run both spammers simultaneously (two
terminals): the *combined* accepted rate should still cap at ~15/s — not 15 for keys
plus another 15 for clicks.
