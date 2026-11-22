# extra flags: make time ARGS="-f c4 -i 50 --rename --flamegraph"
ARGS ?=

.PHONY: prep time mem plots

prep:
	cargo run --release --bin preprocess -- $(ARGS)

time:
	cargo run --release --bin compare -- --exclude gnd $(ARGS)

mem:
	cargo run --release --bin memprof -- --exclude gnd $(ARGS)

plots:
	python3 scripts/analyze.py --plot