set -x
cp --sparse=always target/images/test-kde-disk.img /tmp/vm/sys.img
cp --sparse=always target/images/test-kde-disk.disk /tmp/vm/disk
setsid bash .github/try/boot.sh &
vm() { python3 .github/try/vm.py "$@"; }
sleep 60
vm "shot 1" "dbl 58 50" "wait 15" "shot 2"
vm "key alt-f4" "wait 4" "click 58 50" "wait 2" "key delete" "wait 6" "shot 3"
vm "click 172 772" "wait 12" "type echo hi > Desktop/67.txt; echo hi > 68.txt; ls -R .local/share/Trash; ls .local/state" "wait 12" "shot 4"
vm "click 58 50" "wait 2" "key delete" "wait 5" "click 76 772" "wait 15" "click 629 225" "wait 2" "key delete" "wait 5" "shot 5"
vm "click 315 275" "wait 6" "shot 6"
vm "click 190 600" "wait 2" "type clear; ls Desktop; ls -R .local/share/Trash; tail -n 8 .cache/dolphin.log" "wait 5" "shot 7"
vm "type clear; service restart plasmashell; ls -la Desktop" "wait 25" "shot 8"
set +x
cat /tmp/vm/log
for i in 1 2 3 4 5 6 7 8; do
  python3 -c "from PIL import Image; Image.open('/tmp/vm/$i.png').convert('RGB').save('/tmp/vm/$i.jpg', quality=55)"
  echo "PICTURE $i"; base64 -w 2000 /tmp/vm/$i.jpg; echo "END $i"
done
