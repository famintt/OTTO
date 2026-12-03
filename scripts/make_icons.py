import struct, zlib, sys
from PIL import Image

size = 512
img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
# 圆角方块底 + 青绿渐变 + 白色 X
from PIL import ImageDraw
grad = Image.new("RGBA", (size, size))
gd = ImageDraw.Draw(grad)
for y in range(size):
    t = y / (size - 1)
    r = int(57 + (47 - 57) * t)
    g = int(197 + (143 - 197) * t)
    b = int(187 + (137 - 187) * t)
    gd.line([(0, y), (size, y)], fill=(r, g, b, 255))

mask = Image.new("L", (size, size), 0)
md = ImageDraw.Draw(mask)
md.rounded_rectangle([8, 8, size - 8, size - 8], radius=110, fill=255)
img.paste(grad, (0, 0), mask)

d = ImageDraw.Draw(img)
w = 34
# 白色 X(两条对角线)
d.line([(150, 150), (362, 362)], fill=(255, 255, 255, 255), width=w)
d.line([(362, 150), (150, 362)], fill=(255, 255, 255, 255), width=w)

img.save(r"D:/AI/DSH/ottox/src-tauri/icons/icon.png")
img.resize((32, 32), Image.LANCZOS).save(r"D:/AI/DSH/ottox/src-tauri/icons/32x32.png")
img.resize((128, 128), Image.LANCZOS).save(r"D:/AI/DSH/ottox/src-tauri/icons/128x128.png")
img.resize((256, 256), Image.LANCZOS).save(r"D:/AI/DSH/ottox/src-tauri/icons/128x128@2x.png")
img.save(r"D:/AI/DSH/ottox/src-tauri/icons/icon.ico", sizes=[(16,16),(32,32),(48,48),(64,64),(128,128),(256,256)])
print("icons ok")
