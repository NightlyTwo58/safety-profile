"""Print the raw CSV measurements written by the profiling commands."""

from __future__ import annotations

import argparse
import csv
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, default=Path("output/stats"))
    args = parser.parse_args()

    files = sorted(args.dir.glob("*.csv"))
    if not files:
        raise SystemExit(f"no CSV files in {args.dir}")
    for path in files:
        print(f"\n{path.name}")
        with path.open(newline="") as file:
            for row in csv.reader(file):
                print(",".join(row))


if __name__ == "__main__":
    main()
