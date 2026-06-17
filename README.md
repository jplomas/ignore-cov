# ignore-cov

Exclude ignored code blocks/lines from code coverage output reports. 

`ignore-cov` is a post-processor for code coverage outputs paired with comment-based directives added to your source code. It supports both **Go coverprofiles** (`coverage.out`) and **LCOV tracefiles** (`lcov.info`), making it compatible with Go, Rust, TypeScript, C++, and any other language that produces LCOV data.

The goal of this tool is to make testing explicit. Rather than aiming for an arbitrary coverage goal (like 80%), you can enforce **100% coverage** and explicitly call out any code blocks or lines that cannot or should not be tested, creating a clear audit trail for code reviews.

---

## Installation

### Cargo (Rust Toolchain)
```bash
cargo install --git https://github.com/jplomas/ignore-cov
```

### GitHub Action
You don't need to install anything locally to run it in CI; you can use the GitHub Action directly.

---

## GitHub Action Usage

Add the action to your workflow (e.g. `.github/workflows/coverage.yml`):

### For Rust Projects (LCOV)
```yaml
- name: Run tests and generate LCOV coverage
  run: |
    cargo install cargo-llvm-cov
    cargo llvm-cov --lcov --output-path lcov.info

- name: Filter ignored code from coverage
  uses: jplomas/ignore-cov@v1 # or pin to a tag/commit
  with:
    file: 'lcov.info'
    require-reason: 'true'
```

### For Go Projects (Coverprofile)
```yaml
- name: Run Go tests
  run: go test -coverprofile coverage.out ./...

- name: Filter ignored code from coverage
  uses: jplomas/ignore-cov@v1
  with:
    file: 'coverage.out'
    require-reason: 'true'
    ignore-empty: 'true'
```

---

## CLI Usage

```bash
ignore-cov --file <coverage-file> [options]
```

### Options:
- `--file, -f`: (Required) Path to the coverage profile file.
- `--output, -o`: Path to write the updated coverage profile. If omitted, the input file is overwritten in-place.
- `--root, -r`: Project root directory (defaults to current working directory).
- `--exclude-globs, -g`: Comma-separated glob patterns to exclude entire files (e.g., `**/test/**,**/*_gen.go`).
- `--exclude-regex, -x`: Comma-separated regex patterns to exclude files (e.g., `/test/,.*_generated\.rs$`).
- `--config, -c`: Path to the reasons YAML config file (defaults to `.coverage-reasons.yml` in root).
- `--require-reason`: Fail if any directive is missing a `reason=` attribute.
- `--ignore-empty, -e`: Ignore empty functions (Go coverprofile only).
- `--verbose, -v`: Enable verbose output.

---

## Directives Syntax

### For Rust/LCOV Files (`.rs`, `.ts`, etc.)
Since LCOV is line-based, three types of ignore directives are supported:

1. **Next Line Ignore**
   Ignores the immediately following line of code.
   ```rust
   //coverage:ignore reason=impossible-error
   return Err("this should never happen");
   ```

2. **Range Block Ignore**
   Ignores all lines between the `start` and `end` directives (inclusive).
   ```rust
   //coverage:ignore start reason=bootstrap
   fn setup_debug_logger() {
       println!("Initializing logger...");
       // ...
   }
   //coverage:ignore end
   ```

3. **Whole File Ignore**
   Ignores the entire file.
   ```rust
   //coverage:ignore file reason=generated
   ```

### For Go Files (`.go`)
Go uses block-based coverprofiles:

1. **Block Ignore**
   Ignores the entire statement block containing the comment.
   ```go
   if err != nil {
       //coverage:ignore reason=impossible-error
       panic(err)
   }
   ```

2. **Whole File Ignore**
   Ignores the entire file.
   ```go
   //coverage:ignore file reason=generated
   package main
   ```

---

## Reason Verification

You can require every ignore comment to have a valid reason by placing a `.coverage-reasons.yml` file at your project root:

```yaml
reasons:
  - name: unreachable
    description: "Dead code that cannot be reached by construction"
  - name: impossible-error
    description: "Error return from an operation that cannot fail given its inputs"
  - name: generated
    description: "Generated code"
  - name: bootstrap
    description: "One-off setup code that is not unit-testable"
```

If `--require-reason` is set, any comment missing `reason=...` or using a reason not listed in the config will cause the tool (and your CI run) to fail.

---

## Credits

This project is a Rust port and extension of [go-ignore-cov](https://github.com/quantumcycle/go-ignore-cov) originally created by [Mathieu Durand](https://github.com/matdurand). The original block-ignoring logic and Go coverprofile format support are preserved for backwards compatibility.