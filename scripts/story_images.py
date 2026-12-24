"""Render original images into independent, uniquely named local bundles."""
from hashlib import sha256
from io import BytesIO
from PIL import Image, ImageOps, ImageFilter


def planes(data, figure):
    with Image.open(BytesIO(data)) as im:
        if im.width * im.height > 32_000_000:
            raise ValueError("image too large")
        if not figure:
            if im.format not in ("JPEG", "PNG"):
                raise ValueError("expected JPEG or PNG")
            bg = ImageOps.fit(ImageOps.exif_transpose(im).convert("RGB"),
                              (1920, 1080), Image.Resampling.LANCZOS)
            return {"": bg}
        if (im.mode, im.format) != ("RGBA", "PNG"):
            raise ValueError("expected transparent RGBA PNG")
        canvas = Image.new("RGBA", (1024, 1024))
        body = ImageOps.contain(im, canvas.size, Image.Resampling.LANCZOS)
        canvas.paste(body, ((1024-body.width)//2, 1024-body.height))
        mask = canvas.getchannel("A")
        if mask.getextrema()[0] or not mask.getbbox():
            raise ValueError("missing figure transparency")
        # Extend edge colors under transparent pixels before block compression.
        rgb = canvas.convert("RGB")
        fringe = canvas.convert("RGBa").convert("RGBA").convert("RGB")
        rgb.paste(fringe.filter(ImageFilter.MaxFilter(7)), mask=mask.point(lambda a: 255 if not a else 0))
        empty = Image.new("L", (256, 256))
        return {"": rgb, "a": mask, "f": empty, "fa": empty}


def bundle(codec, path, data):
    figure = path.startswith("CharaFigure/")
    images = planes(data, figure)
    env, stem = codec.image_template(figure)
    name = path.split("/")[1]
    old, = [k for k in env.file.files if k.endswith(".resS")]
    cab = "CAB-" + sha256(path.encode()).hexdigest()[:32]
    stream = bytearray()
    for obj in env.objects:
        if obj.type.name == "AssetBundle":
            tree = obj.read_typetree()
            tree["m_Name"] = tree["m_AssetBundleName"] = path.lower().replace("/", "@")+".unity3d"
            tree["m_Container"] = [(k.replace(stem, name), v) for k, v in tree["m_Container"]]
            obj.save_typetree(tree)
        elif obj.type.name == "Texture2D":
            tex = obj.read()
            suffix = tex.m_Name.removeprefix(stem)
            plane = images.pop(suffix)
            tex.m_Name = name + suffix
            tex.m_Width, tex.m_Height = plane.size
            tex.m_TextureFormat = 50
            blocks = codec.compress(plane.convert("RGBA"), 6, 90, 8)
            ref = tex.m_StreamData
            ref.path = f"archive:/{cab}/{cab}.resS"
            ref.offset = len(stream)
            ref.size = tex.m_CompleteImageSize = len(blocks)
            stream.extend(blocks)
            tex.save()
        else:
            raise ValueError("unexpected template member")
    if images:
        raise ValueError("missing texture plane")
    reader = codec.reader(bytes(stream))
    reader.flags = env.file.files[old].flags
    content = env.file.files[old[:-5]]
    env.file.files = {cab: content, cab+".resS": reader}
    blob = codec.image_pack(env)
    check = codec.image_open(blob)
    for obj in check.objects:
        if obj.type.name == "Texture2D":
            tex = obj.read()
            if not tex.m_Name.startswith(name) or tex.image.size != (tex.m_Width, tex.m_Height):
                raise ValueError("invalid texture")
    return blob
