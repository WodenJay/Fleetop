Click 646 24
Capture cpu
Save-Window $process 460 "$shots\narrow.png"
Save-Window $process 1100 "$shots\restored.png"
Click 110 205
Capture detail
$other = if ($Mode -eq 'cards') { 775 } else { 700 }
Click $other 24
Capture layout
if ((Changes detail layout 35 95 380 70) -gt 60) { throw 'Layout switch closed detail' }
Click 597 24
Capture gpu-detail
if ((Changes before cpu 35 175 950 350) -lt 500) { throw 'CPU cards did not open' }
if ((Changes detail gpu-detail 35 175 950 350) -lt 500) { throw 'Resource switch in detail failed' }
Assert-OriginalBounds
