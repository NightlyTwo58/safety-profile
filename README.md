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

Pass arguments with `ARGS`
`make time ARGS="-f openrisc_luts --rename --flamegraph"`
`-f` is for file (in /inputs), rename executes the renaming pass instead of standard optimizations,flamegraph produces graphs alongside

## Output

```text
output/
  stats/        compare.csv, compare_stages.csv, compare_rename.csv
  flamegraphs/  <circuit>.pipeline.svg
  verilog/      ours/ and yosys/ netlists
```