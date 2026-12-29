"""Generate a gate-level Verilog test input.
Usage: python3 generate.py [N] [OUT.v]"""
import sys

n = int(sys.argv[1]) if len(sys.argv) > 1 else 1000
if n < 1:
    sys.exit("N must be >= 1")
path = sys.argv[2] if len(sys.argv) > 2 else "test_input.v"

ports = ["a", "b", "c"]
# (cell, pins) per gate; "{o}" is that gate's output wire.
gates = [
    ("AND2_X1", ".A1({a}), .A2({a}), .ZN({o})"),      # idempotent
    ("AND2_X1", ".A1({w0}), .A2({b}), .ZN({o})"),     # AND tree
    ("AND2_X1", ".A1({w1}), .A2({c}), .ZN({o})"),     # AND tree
    ("INV_X1",  ".A({w2}), .ZN({o})"),                # double negation
    ("INV_X1",  ".A({w3}), .ZN({o})"),
    ("OR2_X1",  ".A1({w4}), .A2(1'b0), .ZN({o})"),    # OR identity
    ("XOR2_X1", ".A({w5}), .B({b}), .Z({o})"),        # drives the output
    ("NAND2_X1", ".A1({a}), .A2({c}), .ZN({o})"),     # dead logic
]

decls, body = [], []
for i in range(n):
    names = {p: f"{p}{i}" for p in ports}
    wires = [f"n{i}_{k}" for k in range(len(gates))]
    names.update({f"w{k}": w for k, w in enumerate(wires)})
    decls += [f"  wire {w};" for w in wires]
    for k, (cell, pins) in enumerate(gates):
        body.append(f"  {cell} g{i}_{k} ({pins.format(o=wires[k], **names)});")
    body.append(f"  assign y{i} = {wires[6]};")

inputs = [f"{p}{i}" for i in range(n) for p in ports]
outputs = [f"y{i}" for i in range(n)]
with open(path, "w") as f:
    f.write(f"module top({', '.join(inputs + outputs)});\n")
    f.writelines(f"  input {x};\n" for x in inputs)
    f.writelines(f"  output {x};\n" for x in outputs)
    f.write("\n".join(decls + body) + "\nendmodule\n")
print(f"{path}: {n * len(gates)} gates")
