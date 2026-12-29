#!/bin/bash
# the block pack and the light pack again, into RES and ~/hzr-calc
source "$(dirname "$0")/env.sh"
bash "$D/pcbuild.sh"
$PC --blocks-pack "$RES" ~/hzr.pack ~/hzr-blocks.pack ~/hzr-light.pack | tail -2
cp ~/hzr-blocks.pack "$RES/nspire-blocks.pack"; cp ~/hzr-blocks.pack ~/hzr-calc/nspire-blocks.pack.tns
cp ~/hzr-light.pack "$RES/nspire-light.pack"
python3 -c "import zlib,sys; open(sys.argv[2],'wb').write(zlib.compress(open(sys.argv[1],'rb').read(),9))" ~/hzr-light.pack ~/hzr-calc/nspire-light.pack.z.tns
