#!/usr/bin/env python3
"""Validate DXF files with ezdxf's auditor (optional; CI does not run this).

    python3 -m pip install ezdxf
    cargo test -p c360-io --test dxf -- --ignored   # writes target/tmp/c360-io-oracle/*.dxf
    python3 crates/io/tests/oracle/dxf_check.py target/tmp/c360-io-oracle/*.dxf

For each file: load it with ezdxf, run `doc.audit()`, and print the DXF version, the
entity counts per type in model space, and every error and fix the auditor reports.
Exits with status 1 if any file fails to load or has audit errors.
"""

import collections
import sys

import ezdxf


def check(path: str) -> bool:
    try:
        doc = ezdxf.readfile(path)
    except Exception as e:  # noqa: BLE001 - report whatever ezdxf raises
        print(f"{path}: FAILED to load: {e}")
        return False
    auditor = doc.audit()
    counts = collections.Counter(e.dxftype() for e in doc.modelspace())
    layers = sorted(layer.dxf.name for layer in doc.layers)
    print(f"{path}: {doc.dxfversion}, $INSUNITS={doc.header.get('$INSUNITS')}, "
          f"entities {dict(counts)}, layers {layers}")
    for error in auditor.errors:
        print(f"  error: {error.message}")
    for fix in auditor.fixes:
        print(f"  fixed: {fix.message}")
    ok = not auditor.has_errors
    print(f"  audit: {len(auditor.errors)} errors, {len(auditor.fixes)} fixes -> "
          f"{'OK' if ok else 'FAILED'}")
    return ok


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    results = [check(path) for path in sys.argv[1:]]
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main())
