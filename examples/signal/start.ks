*start|Signal Station
@sky src=assets/day.png
@fg src=assets/watch.png pos=center
@bgm cue=BGM_EVENT_998 storage=assets/probe440.wav
#Relay
The eastern lamp is listening.[p]
@sky src=assets/dusk.png
@fg src=assets/smile.png pos=center
@stopbgm cue=BGM_EVENT_998
@se cue=98_switchtest storage=assets/probe880.wav
The western lamp answers.[p]
[link storage="routes.ks" target=*quiet]A. Douse the lamps[endlink]
[link target=*reply]B. Return the signal[endlink]
[s]
