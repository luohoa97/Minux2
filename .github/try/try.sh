setsid bash .github/try/boot.sh </dev/null >/dev/null 2>&1 &
vm() { python3 .github/try/vm.py "$@"; }
sleep 45
[ -n "$SKIP" ] || vm "shot 1" "dbl 58 50" "wait 12" "shot 2" "key alt-f4" "wait 4"
vm "click 58 50" "wait 2" "key delete" "wait 6" "shot 3"
vm "click 31 772" "wait 5" "click 80 403" "wait 4" "click 320 330" "wait 1" "shot 4" "wait 10"
vm "type echo hi > Desktop/67.txt; echo hi > 68.txt; ls -R .local/share/Trash" "wait 8" "shot 5"
vm "click 58 50" "wait 2" "key delete" "wait 5" "click 76 772" "wait 12" "key 6" "key 8" "wait 2" "shot 6" "key delete" "wait 5" "shot 7" "key alt-f4" "wait 4"
vm "click 640 500" "wait 2" "type clear; ls Desktop; ls -R .local/share/Trash; tail -n 5 .cache/dolphin.log; tail -n 5 .cache/plasma/plasmashell.log" "wait 5" "shot 8"
vm "type clear; service restart plasmashell; ls -la Desktop .local/plasma/state" "wait 20" "shot 9"
vm "click 76 772" "wait 12" "key ctrl-l" "wait 1" "type trash:/" "wait 6" "shot 10"
cat /tmp/vm/log
for i in 1 2 3 4 5 6 7 8 9 10; do
  [ -e /tmp/vm/$i.png ] || continue
  python3 -c "from PIL import Image; Image.open('/tmp/vm/$i.png').convert('RGB').save('/tmp/vm/$i.jpg', quality=55)"
  echo "PICTURE $i"; base64 -w 2000 /tmp/vm/$i.jpg; echo "END $i"
done
kill $(pgrep qemu-system)
