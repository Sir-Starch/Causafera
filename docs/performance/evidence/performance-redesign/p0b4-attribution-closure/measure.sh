set -u
cd /projects/Causafera/Causafera
cargo build --offline --release -p causafera-runtime --example simulation_cost --example simulation_cost_native || exit 1
cp target/release/examples/simulation_cost target/p0b4-control/counted
cp target/release/examples/simulation_cost_native target/p0b4-control/native-after
out=target/p0b4
mkdir "$out" || exit 1
sha256sum target/p0b4-control/{native-before,native-after,counted} > $out/binaries.sha256
run() { # binary label case ticks profile
  target/p0b4-control/$1 baseline --case $3 --ticks $4 --repetitions 1 --budget-seconds 45 --profile $5 --output $out/$2 > $out/$2.log 2>&1
  echo "$2 exit=$? $(tail -1 $out/$2.log | cut -c1-200)"
}
for r in 0 1 2; do
  run native-before wet9-1-nbefore-$r wet9 1 false
  run native-after wet9-1-nafter-$r wet9 1 false
  run counted wet9-1-coff-$r wet9 1 false
  run counted wet9-1-con-$r wet9 1 true
done
run counted wet9-3-con wet9 3 true
run counted dry9-1-con dry9 1 true
run counted dry9-3-con dry9 3 true
run counted vertical1-3-con vertical1 3 true
echo MATRIX-DONE
