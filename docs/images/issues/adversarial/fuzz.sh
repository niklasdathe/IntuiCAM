#!/bin/bash
# fuzz.sh from to [extra args]
from=$1; to=$2; shift 2
mkdir -p fz
for s in $(seq $from $to); do
  loop=$(python3 gen.py $s fz/p$s.stl) || { echo "$s genfail"; continue; }
  echo "$loop" > fz/p$s.loop
  st=$(date +%s.%N)
  timeout 120 /home/user/IntuiCAM/target/release/intuicam plan fz/p$s.stl -o fz/p$s.ngc --tool-table fz/p$s.tbl --json fz/p$s.json "$@" > fz/p$s.log 2>&1; ec=$?
  t=$(echo "$(date +%s.%N)-$st"|bc|cut -c1-5)
  pan=$(grep -c panicked fz/p$s.log)
  crit=$(grep -c '^critical' fz/p$s.log)
  lc=-; orc=-
  if [ -s fz/p$s.ngc ] && grep -q "G7\|G18" fz/p$s.ngc && ! grep -q '^G10\|O1' fz/p$s.ngc; then
     if ./rs274.sh -t fz/p$s.tbl -g fz/p$s.ngc > fz/p$s.canon 2>&1 && grep -q PROGRAM_END fz/p$s.canon && ! grep -qi error fz/p$s.canon; then lc=ok; else lc=FAIL; fi
     python3 orient.py fz/p$s.loop fz/p$s.json > fz/p$s.oloop 2>/dev/null; orc=$(python3 oracle.py fz/p$s.ngc "$(cat fz/p$s.oloop)" 2>/dev/null | head -1 | cut -c1-80)
  fi
  echo "$s ec=$ec t=$t pan=$pan crit=$crit lc=$lc oracle=$orc"
  rm -f fz/p$s.ngc_ 
done
