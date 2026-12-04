# Safety-Profile

Benchmarks the [Safety-Net](https://github.com/matth2k/safety-net) /
[Safety-Pass](https://github.com/matth2k/safety-pass) /
[NL-Compiler](https://github.com/matth2k/nl-compiler) pass pipeline against a
[Yosys](https://github.com/YosysHQ/yosys) baseline.
[EqMap](https://github.com/cornell-zhang/eqmap) is used only to generate inputs.

Requires Rust, `yosys` on `PATH`, and Python.

## Workflow

| Task              | Command      |
|-------------------|--------------|
| Convert netlists  | `make prep`  |
| Time Comparison   | `make time`  |
| Memory Comparison | `make mem`   |

Pass arguments with `ARGS`:

```sh
make time ARGS="-f openrisc_luts -i 50 --rename --flamegraph"
```

| Target | Options |
|--------|---------|
| `time` | `[PATH...]`, `-f, --filter <TEXT>`, `--exclude <TEXT>`, `-o, --out-dir <DIR>`, `-i, --iters <N>`, `--warmup <N>`, `--rename`, `--no-yosys`, `--flamegraph`, `--flame-secs <SECONDS>`, `--checkpoint`, `--startfrom` |
| `prep` | `[RAW_DIR] [OUT_DIR]`, `--techmap <FILE>`, `-k, --k <N>` |
| `mem` | `[PATH...]`, `-f, --filter <TEXT>`, `--exclude <TEXT>`, `-o, --out-dir <DIR>`, `--no-yosys`, `--checkpoint`, `--startfrom` |

`--rename` adds the pipeline compared to Yosys net-rename comparison.
`--checkpoint` writes checkpoints under `output/checkpoints/`.
`--startfrom` uses them for a later time or memory run.

## Output

```text
output/
  stats/        compare.csv, compare_stages.csv, compare_rename.csv
  flamegraphs/  <circuit>.pipeline.svg
  verilog/      ours/ and yosys/ netlists
```
