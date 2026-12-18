# key-spammer.ps1 — fire synthetic key presses to test the input-action rate limiter.
#
# Injected keystrokes go through the same WH_KEYBOARD_LL hook rdev listens on,
# so the Desk Guards input plugin treats them as real key presses.
#
# Each "punch" is a full KEYDOWN + KEYUP pair. This matters: the plugin suppresses
# key-repeat by tracking held keys, so a KEYDOWN without a matching KEYUP would only
# emit ONCE no matter how many downs you send. Down+up per iteration = N real presses.
#
# Usage examples:
#   .\key-spammer.ps1                          # 100 presses of 'a' as fast as possible
#   .\key-spammer.ps1 -Key j -Presses 300      # burst of 300 'j'
#   .\key-spammer.ps1 -Presses 60 -DelayMs 16  # ~60 presses/s (paced)
#
# WARNING: synthetic keystrokes go to the FOCUSED window (unlike clicks). Focus an
# empty Notepad / throwaway text box first so the flood of characters lands somewhere
# harmless — the plugin's GLOBAL hook still sees every key regardless of focus.

param(
    [char]$Key = 'a',          # which key to press (letter or digit)
    [int]$Presses = 100,       # how many presses to send
    [int]$DelayMs = 0,         # delay between presses (0 = flat out)
    [int]$CountdownSec = 3      # seconds to switch focus before it starts
)

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class KeySim {
    [DllImport("user32.dll")]
    public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, IntPtr dwExtraInfo);
    public const uint KEYUP = 0x0002;
    public static void Press(byte vk) {
        keybd_event(vk, 0, 0,     IntPtr.Zero);  // key down
        keybd_event(vk, 0, KEYUP, IntPtr.Zero);  // key up  -> releases the held-key guard
    }
}
"@

# Virtual-key code: for A-Z / 0-9 the VK equals the ASCII of the uppercase char.
$vk = [byte][char]::ToUpper($Key)

Write-Host "Focus an empty text box now. Sending $Presses '$Key' presses (delay ${DelayMs}ms) in..."
for ($i = $CountdownSec; $i -gt 0; $i--) { Write-Host "  $i"; Start-Sleep -Seconds 1 }

$sw = [System.Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt $Presses; $i++) {
    [KeySim]::Press($vk)
    if ($DelayMs -gt 0) { Start-Sleep -Milliseconds $DelayMs }
}
$sw.Stop()

$seconds = [math]::Round($sw.Elapsed.TotalSeconds, 2)
$rate = if ($seconds -gt 0) { [math]::Round($Presses / $seconds, 1) } else { "inf" }
Write-Host ""
Write-Host "Sent $Presses presses in ${seconds}s (~$rate presses/s)."
Write-Host "Now check the plugin's stderr:"
Write-Host "  accepted -> lines '[deskguards-input] emit input-action ...'"
Write-Host "  (keys share ONE budget with mouse clicks; accepted caps near max_keys_per_second, default 15/s)"
