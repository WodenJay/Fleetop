Open-Settings
Capture general
Click 80 296
Capture about
if ((Changes general about 270 160 800 420) -lt 300) { throw 'About did not open' }
if ((Changes general about 20 320 210 135) -gt 20) { throw 'About expanded sidebar entries' }
Assert-OriginalBounds
