.PHONY: check coverage coverage-all complexity e2e

COMPLEXITY_MAX ?= 10

define COMPLEXITY_GATE
import json
import os
import pathlib
import sys

limit = int(os.environ["COMPLEXITY_MAX"])
out = pathlib.Path(os.environ["OUT"])

def rank(value):
    if value <= 5:
        return "A"
    if value <= 10:
        return "B"
    if value <= 20:
        return "C"
    if value <= 30:
        return "D"
    if value <= 40:
        return "E"
    return "F"

violations = []
total = 0
maximum = 0
for path in sorted(out.rglob("*.json")):
    data = json.loads(path.read_text())
    stack = [data]
    while stack:
        space = stack.pop()
        if not isinstance(space, dict):
            continue
        if space.get("kind") == "function" and "metrics" in space:
            value = int(space["metrics"]["cyclomatic"]["sum"])
            total += 1
            maximum = max(maximum, value)
            if value > limit:
                violations.append((data.get("name", "?"), space.get("start_line", 0), space.get("name", "?"), value))
        stack.extend(space.get("spaces", []))

if total == 0:
    print("no Rust files were analysed", file=sys.stderr)
    sys.exit(2)

if violations:
    for file, line, name, value in sorted(violations, key=lambda item: (-item[3], item[0], item[1])):
        print(f"{file}:{line} {name}: cyclomatic {value} (rank {rank(value)})")
    print(f"complexity gate: maximum {limit} (rank {rank(limit)}), found {len(violations)} exceeded function(s)", file=sys.stderr)
    sys.exit(1)

print(f"complexity gate: {total} functions, maximum {maximum} (rank {rank(maximum)}), limit {limit} (rank {rank(limit)})")
endef
export COMPLEXITY_GATE

check: complexity
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace --all-targets

complexity:
	@command -v rust-code-analysis-cli >/dev/null 2>&1 || { \
		echo "rust-code-analysis-cli not found; install with: cargo binstall rust-code-analysis-cli" >&2; \
		exit 2; \
	}
	@out=$$(mktemp -d); trap 'rm -rf "$$out"' EXIT; \
		rust-code-analysis-cli -m -p crates -I '*.rs' -X '**/target/**' -O json -o "$$out"; \
		OUT="$$out" COMPLEXITY_MAX=$(COMPLEXITY_MAX) python3 -c "$$COMPLEXITY_GATE"

coverage:
	cargo llvm-cov --workspace --all-targets --lcov --output-path lcov.info
	@awk -F'[:,]' '/^SF:/ {file=$$2; next} /^DA:/ {seen++; if ($$3 == 0 && file !~ /src\/main\.rs$$/ && file !~ /\/registry\//) {print file ":" $$2; bad=1}} END {if (seen == 0) {print "no coverage data" > "/dev/stderr"; exit 2} exit bad}' lcov.info

coverage-all: coverage e2e

e2e:
	cargo build -p avatar-generator
	cargo leptos build -p avatar-leptos
	cargo fmt --manifest-path crates/avatar-e2e/Cargo.toml -- --check
	CARGO_TARGET_DIR=target cargo clippy --manifest-path crates/avatar-e2e/Cargo.toml --all-targets -- -D warnings
	CARGO_TARGET_DIR=target cargo test --manifest-path crates/avatar-e2e/Cargo.toml -- --test-threads=1
