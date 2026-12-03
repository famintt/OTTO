import zipfile, shutil, os
src = r"D:/AI/DSH/ottox/core/mihomo.zip"
dst = r"D:/AI/DSH/ottox/core"
with zipfile.ZipFile(src) as z:
    print(z.namelist())
    for n in z.namelist():
        if n.lower().endswith(".exe"):
            with z.open(n) as f, open(os.path.join(dst, "mihomo.exe"), "wb") as o:
                shutil.copyfileobj(f, o)
            print("extracted", n)
print(os.path.getsize(os.path.join(dst, "mihomo.exe")))
