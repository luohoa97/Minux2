cd /tmp/vm
qemu-system-x86_64 -accel kvm -accel tcg -vga virtio -machine q35,vmport=on -cpu qemu64,+smep,+smap,+rdrand,+aes -smp 4 -m ${M:-3G} -net none \
 -drive file=/tmp/vm/sys.img,if=none,id=d0,format=raw -device virtio-blk-pci,drive=d0,disable-legacy=on,bootindex=0 \
 -drive file=/tmp/vm/disk,if=none,id=d1,format=raw -device virtio-blk-pci,drive=d1,disable-legacy=on \
 -display none -vnc unix:/tmp/vm/vnc -qmp unix:/tmp/vm/qmp,server=on,wait=off -serial file:/tmp/vm/log -serial null -no-reboot >/tmp/vm/out 2>&1
