# click-spammer.ps1 — fire synthetic left-clicks to test the input-action rate limiter.
#
# Injected clicks go through the same WH_MOUSE_LL hook rdev listens on, so the
# Desk Guards input plugin treats them as real clicks.
#
# Usage examples:
#   .\click-spammer.ps1                        # 100 clicks as fast as possible
#   .\click-spammer.ps1 -Clicks 300            # burst of 300
#   .\click-spammer.ps1 -Clicks 60 -DelayMs 16 # ~60 clicks/s (paced, realistic-ish)
#
# WARNING: clicks land at the CURRENT cursor position. Park the mouse over the
# game overlay (or an empty desktop area) so you don't click real UI buttons.

param(
    [int]$Clicks = 100,        # how many clicks to send
    [int]$DelayMs = 0,         # delay between clicks (0 = flat out)
    [int]$CountdownSec = 3     # seconds to switch focus to the game before it starts
)

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class MouseSim {
    [DllImport("user32.dll")]
    public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, IntPtr dwExtraInfo);
    public const uint LEFTDOWN = 0x0002;
    public const uint LEFTUP   = 0x0004;
    public static void Click() {
        mouse_event(LEFTDOWN, 0, 0, 0, IntPtr.Zero);
        mouse_event(LEFTUP,   0, 0, 0, IntPtr.Zero);
    }
}
"@

Write-Host "Move the cursor over the game now. Sending $Clicks clicks (delay ${DelayMs}ms) in..."
for ($i = $CountdownSec; $i -gt 0; $i--) { Write-Host "  $i"; Start-Sleep -Seconds 1 }

$sw = [System.Diagnostics.Stopwatch]::StartNew()
for ($i = 0; $i -lt $Clicks; $i++) {
    [MouseSim]::Click()
    if ($DelayMs -gt 0) { Start-Sleep -Milliseconds $DelayMs }
}
$sw.Stop()

$seconds = [math]::Round($sw.Elapsed.TotalSeconds, 2)
$rate = if ($seconds -gt 0) { [math]::Round($Clicks / $seconds, 1) } else { "inf" }
Write-Host ""
Write-Host "Sent $Clicks clicks in ${seconds}s (~$rate clicks/s)."
Write-Host "Now check the plugin's stderr:"
Write-Host "  accepted -> lines '[deskguards-input] emit input-action ...'"
Write-Host "  blocked  -> lines '[deskguards-input] mouse click dropped by rate limiter'"
Write-Host "With the fix, accepted should cap near max_keys_per_second (default 15) per second."
