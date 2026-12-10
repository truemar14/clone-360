#!/usr/bin/env python3
"""Regenerate the DXF samples in crates/io/tests/data with ezdxf, an independent DXF
producer (optional; the samples are committed).

    python3 crates/io/tests/oracle/make_dxf_samples.py crates/io/tests/data
"""

import sys
from pathlib import Path

import ezdxf
from ezdxf.enums import TextEntityAlignment


def sketch(path: Path) -> None:
    """R2018 sketch in inches with every entity type the reader handles."""
    doc = ezdxf.new("R2018", setup=False)
    doc.header["$INSUNITS"] = 1
    for name in ("Outline", "Holes", "Curves"):
        doc.layers.add(name)
    msp = doc.modelspace()
    msp.add_line((0, 0), (4, 0), dxfattribs={"layer": "Outline"})
    msp.add_arc((4, 1), 1, 270, 90, dxfattribs={"layer": "Outline"})
    msp.add_lwpolyline(
        [(4, 2, 0, 0, 0), (0, 2, 0, 0, 1), (0, 0, 0, 0, 0)],
        format="xyseb",
        close=False,
        dxfattribs={"layer": "Outline"},
    )
    msp.add_circle((1, 1), 0.25, dxfattribs={"layer": "Holes"})
    msp.add_ellipse((2, 1), major_axis=(0.5, 0), ratio=0.5, start_param=0,
                    end_param=3.141592653589793, dxfattribs={"layer": "Curves"})
    msp.add_open_spline([(0, 3), (1, 4), (2, 3), (3, 4)], degree=3,
                        dxfattribs={"layer": "Curves"})
    msp.add_rational_spline([(0, 5), (1, 6), (2, 5)], weights=[1, 0.5, 1], degree=2,
                            dxfattribs={"layer": "Curves"})
    msp.add_spline(fit_points=[(0, 7), (1, 7.5), (2, 7), (3, 7.5)],
                   dxfattribs={"layer": "Curves"})
    msp.add_polyline2d([(5, 0), (6, 0), (6, 1)], close=True,
                       dxfattribs={"layer": "Outline"})
    # A circle drawn with a mirrored object coordinate system: OCS (1, 1) is WCS (-1, 1).
    msp.add_circle((1, 1), 0.5, dxfattribs={"layer": "Holes", "extrusion": (0, 0, -1)})

    bolt = doc.blocks.new(name="Bolt", base_point=(0.5, 0))
    bolt.add_circle((0.5, 0), 0.125)  # layer 0: takes the INSERT's layer
    bolt.add_line((0.5, 0), (1, 0), dxfattribs={"layer": "Outline"})
    msp.add_blockref("Bolt", (3, 1), dxfattribs={"layer": "Holes", "rotation": 90})
    msp.add_blockref("Bolt", (3, 2), dxfattribs={"layer": "Holes", "xscale": 2, "yscale": 1})

    msp.add_text("Clone 360", height=0.2).set_placement((0, -1), align=TextEntityAlignment.LEFT)
    msp.add_3dface([(0, 0, 0), (1, 0, 0), (1, 1, 1)])
    doc.saveas(path)


def sketch_r12(path: Path) -> None:
    """R12 file: no handles, no $INSUNITS, old-style POLYLINE."""
    doc = ezdxf.new("R12", setup=False)
    msp = doc.modelspace()
    msp.add_line((0, 0), (10, 0), dxfattribs={"layer": "A"})
    msp.add_circle((5, 5), 2, dxfattribs={"layer": "B"})
    msp.add_arc((10, 5), 5, 270, 90, dxfattribs={"layer": "A"})
    msp.add_polyline2d([(0, 10), (10, 10)], dxfattribs={"layer": "A"})
    block = doc.blocks.new(name="SQUARE")
    block.add_polyline2d([(0, 0), (1, 0), (1, 1), (0, 1)], close=True)
    msp.add_blockref("SQUARE", (20, 0), dxfattribs={"xscale": 3, "yscale": 3})
    doc.saveas(path)


def main() -> int:
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "crates/io/tests/data")
    sketch(out / "sketch.dxf")
    sketch_r12(out / "sketch_r12.dxf")
    return 0


if __name__ == "__main__":
    sys.exit(main())
