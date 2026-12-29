$order = Drag-FirstCard
if ($order -ne ($aliases[1,0,2,3,4,5,6,7] -join ',')) { throw "Unexpected saved order: $order" }
$height = if ($Mode -eq 'overview') { 65 } else { 170 }
if ((Changes before preview 40 170 180 $height) -lt 50 -or (Changes preview dropped 40 170 180 $height) -gt 30) { throw 'First card did not move in preview or changed on release' }
Assert-OriginalBounds
