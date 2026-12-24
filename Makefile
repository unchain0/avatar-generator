.PHONY: check coverage

check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace --all-targets

coverage:
	cargo llvm-cov --workspace --all-targets --lcov --output-path lcov.info
	@awk -F'[:,]' '/^SF:/ {file=$$2; next} /^DA:/ {seen++; if ($$3 == 0 && file !~ /src\/main\.rs$$/ && file !~ /\/registry\//) {print file ":" $$2; bad=1}} END {if (seen == 0) {print "no coverage data" > "/dev/stderr"; exit 2} exit bad}' lcov.info
