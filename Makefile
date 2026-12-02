# time ARGS: [PATH...] [-f TEXT] [--exclude TEXT] [-o DIR] [-i N] [--warmup N]
#            [--stages] [--rename] [--csv] [--no-yosys] [--flamegraph] [--flame-secs SECONDS]
# prep ARGS: [RAW_DIR] [OUT_DIR] [--techmap FILE] [-k N]
# mem ARGS: [PATH...] [-f TEXT] [--exclude TEXT] [-o DIR] [--no-yosys]
ARGS ?=

.PHONY: prep time mem plots

prep:
	cargo run --release --bin preprocess -- $(ARGS)

time:
	cargo run --release --bin compare -- --exclude gnd $(ARGS)

mem:
	cargo run --release --bin memprof -- --exclude gnd $(ARGS)

plot:
	python3 src/analyze.py --plot