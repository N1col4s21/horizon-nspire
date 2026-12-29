#!/bin/bash
# out2/: the same program, the block atlas at 8x8
set -e
source "$(dirname "$0")/env.sh"
rm -rf ~/hzr-calc8; cp -r ~/hzr-calc ~/hzr-calc8
$PC --atlas8 ~/hzr.atlas ~/hzr8.atlas
python3 -c "import zlib,sys; open(sys.argv[2],'wb').write(zlib.compress(open(sys.argv[1],'rb').read(),9))" ~/hzr8.atlas ~/hzr-calc8/nspire.atlas.z.tns
mkdir -p "$H/out2"
$PC --bundle ~/hzr-calc8 "$H/out2/hzport_data.tns" | tail -1
cp "$H/out/hzport.tns" "$H/out2/hzport.tns"
