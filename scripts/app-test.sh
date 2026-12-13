#!/bin/bash
# app-test.sh start | peer <kB/s> | js "<code>" [picture]
cd "$(dirname "$0")/.." || exit 1
case $1 in
  start) (./bin/honryuu-test.exe --home "$(cygpath -w "$PWD/testdata/home-app")" >> testdata/home-app/out.txt 2>&1 &); for i in $(seq 40); do sleep .5; node app/dev/drive.mjs "1" >/dev/null 2>&1 && break; done;;
  peer) (./testdata/peer/honryuu-testpeer.exe run "$(cygpath -w "$PWD/testdata/peer")" "$(cygpath -w "$PWD/testdata/home-app/test-endpoint.txt")" "$2" > testdata/peer/out-app.txt 2>&1 &);;
  js) node app/dev/drive.mjs "$2" $3;;
esac
