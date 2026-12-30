setsid bash .github/try/boot.sh </dev/null >/dev/null 2>&1 &
vm() { python3 .github/try/vm.py "$@"; }
sleep 45
vm "shot 1" "dbl 58 50" "wait 12" "shot 2" "key ctrl-q" "wait 4"
vm "click 58 50" "wait 2" "key delete" "wait 6" "shot 3"
vm "click 31 772" "wait 5" "click 80 403" "wait 4" "click 320 330" "wait 12"
vm "type echo hi > Desktop/67.txt; echo hi > 68.txt; mkdir folder" "wait 8" "shot 4"
vm "click 58 50" "wait 2" "key delete" "wait 5" "click 76 772" "wait 12" "key 6" "key 8" "wait 2" "key delete" "wait 5" "key f" "key o" "wait 2" "key delete" "wait 5" "shot 5"
vm "click 305 279" "wait 6" "shot 6" "key ctrl-q" "wait 4"
vm "click 640 600" "wait 2" "type clear; ls -R . .local/share/Trash" "wait 5" "shot 7"
vm "type clear; service restart plasmashell; ls .local/plasma/state Desktop" "wait 25" "shot 8"
cat /tmp/vm/log
for i in 1 2 3 4 5 6 7 8 9 10; do
  [ -e /tmp/vm/$i.png ] || continue
  python3 -c "from PIL import Image; Image.open('/tmp/vm/$i.png').convert('RGB').save('/tmp/vm/$i.jpg', quality=55)"
  echo "PICTURE $i"; base64 -w 2000 /tmp/vm/$i.jpg; echo "END $i"
done
kill $(pgrep qemu-system)
