#!/bin/bash
# SPIKE, UNTESTED. Removes the spike input method.
set -u
cd "$(dirname "$0")"
killall RightTypeSpike 2>/dev/null || true
rm -rf "$HOME/Library/Input Methods/RightTypeSpike.app" build
cat <<'MSG'
ลบ RightTypeSpike.app แล้ว
เหลือขั้นสุดท้าย: เปิด System Settings > Keyboard > Text Input > Input Sources > Edit…
ถ้ายังเห็น "RightType Spike" ให้เลือกแล้วกดปุ่ม − (ลบ) ถ้ารายการยังค้าง ให้ออกจากระบบแล้วเข้าใหม่
MSG
