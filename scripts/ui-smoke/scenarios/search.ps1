Send-Input $window 0x100 27 1
Send-Input $window 0x101 27 1
Capture cleared
if ((Changes before expanded 520 8 260 35) -lt 60 -or (Changes before cleared 520 8 260 35) -gt 30) { throw 'Search did not expand and collapse' }
if ((Changes before filtered 50 180 400 170) -lt 150 -or (Changes before cleared 50 180 400 170) -gt 50) { throw 'Search did not filter and restore hosts' }
Assert-OriginalBounds
