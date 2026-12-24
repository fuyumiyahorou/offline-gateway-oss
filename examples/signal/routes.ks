*quiet
[eval exp="f.reply=false"][jump target=*check]
*reply
[eval exp="f.reply=true"][eval exp="f.level=2"][jump target=*check]
*check
[if exp="!f.reply"][jump target=*lost][elsif exp="f.level>=2"][jump target=*channel][else][jump target=*lost][endif]
*lost
[image layer=base storage=assets/dusk.png]
[ch pos=left storage=assets/watch.png]
The last beam falls into the water.[p]
[hide pos=left]
The shore goes quiet.[p]
[s]
*channel
[bg storage=assets/day.png]
[ch pos=right storage=assets/smile.png]
Clear the channel before the tide turns.[p]
[jump target=*home]
*home
[bg storage=assets/dusk.png]
[ch pos=center storage=assets/smile.png]
Both lamps glow. The fleet is home.[p]
[s]
