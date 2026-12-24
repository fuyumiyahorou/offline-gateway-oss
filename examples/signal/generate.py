"""Original procedural illustrations for the signal station demo."""
from pathlib import Path
from math import sin
from random import Random
import struct
import wave
from math import tau
from PIL import Image, ImageDraw


def probe(hz, seconds):
    """Dual mono PCM16 calibration signal at -12 dBFS, no playback."""
    amplitude = 32768 * 10 ** (-12 / 20)
    return b"".join(struct.pack("<h", round(amplitude * sin(tau * hz * i / 44100))) * 2
                    for i in range(seconds * 44100))


def render(root):
    root.mkdir(exist_ok=True, parents=True)
    for name, hz, seconds in [("probe440", 440, 4), ("probe880", 880, 1)]:
        with wave.open(str(root / (name + ".wav")), "wb") as output:
            output.setparams((2, 2, 44100, 0, "NONE", ""))
            output.writeframes(probe(hz, seconds))
    for dusk in (False, True):
        image = Image.new("RGB", (1920, 1080))
        draw = ImageDraw.Draw(image)
        top, bottom = ((28, 22, 89), (253, 129, 116)) if dusk else ((6, 83, 135), (100, 224, 216))
        for y in range(1080):
            draw.line((0,y,1920,y), tuple(int(a+(b-a)*min(1,y/735)) for a,b in zip(top,bottom)))
        rand = Random(35)
        for i in range(180):
            x,y = rand.randrange(1920),rand.randrange(480)
            draw.ellipse((x,y,x+2,y+2),fill="#fde7b8")
        x = 1430 if dusk else 465
        draw.ellipse((x-125,245,x+125,495), fill="#ffe9bb")
        for i,color in enumerate(["#485089" if dusk else "#167894","#172e55","#0c2240"]):
            ridge = [(x, 650+i*115-abs(sin(x/270+i)*159)-rand.randrange(23)) for x in range(0,1960,40)]
            draw.polygon(ridge+[(1920,1080),(0,1080)], fill=color)
        draw.rectangle((0,750,1920,1080),fill="#133855" if dusk else "#09688a")
        for i in range(270):
            x,y=rand.randrange(1920),rand.randrange(755,1080)
            draw.line((x,y,x+rand.randrange(6,92),y), fill="#897199" if dusk else "#35a9b4",width=2)
        for x in (313,1520):
            draw.polygon([(x,405),(x+39,405),(x+72,783),(x-31,783)],fill="#102442")
            draw.rectangle((x-19,384,x+58,450), fill="#ffe5a1")
            draw.polygon([(x-50,384),(x+20,331),(x+89,384)], fill="#14294a")
        image.save(root/("dusk.png" if dusk else "day.png"))
    for awake in (False, True):
        image = Image.new("RGBA",(2048,2048))
        draw = ImageDraw.Draw(image)
        ink, cream, teal = "#0d243b","#fff2c8","#159b99"
        def box(x,y,w,h,r,c):
            draw.rounded_rectangle((x,y,x+w,y+h),r,c,ink,20)
        box(994,300,60,270,28,ink)
        draw.ellipse((944,190,1104,350),fill="#ff8956",outline=ink,width=20)
        box(598,1100,852,1120,340,teal)
        box(793,1160,462,890,160,cream)
        box(456,470,1136,770,306,cream)
        box(536,600,976,501,216,ink)
        for x in [793,1255]:
            if awake:
                draw.arc((x-102,758,x+102,947),190,350,fill="#ffde75",width=40)
            else:
                draw.ellipse((x-49,765,x+49,899),fill="#65f5e7")
        draw.arc((916,844,1132,993),25,155,fill=cream,width=22)
        box(900,1377,248,144,65,"#ff8956")
        canvas = Image.new("RGBA", (1024,1024))
        canvas.paste(image.resize((816,816),Image.Resampling.LANCZOS), (104,55))
        canvas.save(root/("smile.png" if awake else "watch.png"))


if __name__ == "__main__":
    import sys
    render(Path(sys.argv[1]))
