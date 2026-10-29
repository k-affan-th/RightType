#!/bin/bash
# SPIKE, UNTESTED. Builds and copies the spike input method to ~/Library/Input Methods.
set -euo pipefail
cd "$(dirname "$0")"
./build.sh
DEST="$HOME/Library/Input Methods"
mkdir -p "$DEST"
killall RightTypeSpike 2>/dev/null || true
rm -rf "$DEST/RightTypeSpike.app"
cp -R build/RightTypeSpike.app "$DEST/"
cat <<'MSG'

ติดตั้งไฟล์แล้วที่ ~/Library/Input Methods/RightTypeSpike.app
ขั้นต่อไป (ทำเอง):
 1. เปิด System Settings > Keyboard > Text Input > Input Sources > Edit… > ปุ่ม +
 2. เลือกภาษา Thai (ไทย) แล้วหา "RightType Spike" กด Add
    ถ้าไม่เห็น ให้ออกจากระบบ (Log Out) แล้วเข้าใหม่ จากนั้นลองอีกครั้ง
 3. เปิด TextEdit เลือก RightType Spike จากเมนู input source บนแถบเมนู
ถอนออก: ./uninstall.sh
MSG
