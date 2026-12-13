# Regenerate the FreeCAD STEP fixtures: freecadcmd -c "exec(open('generate.py').read())"
import FreeCAD, Part
from FreeCAD import Vector as V

shapes = {}
shapes["cyl_side_hole"] = Part.makeCylinder(10, 30).cut(
    Part.makeCylinder(3, 40, V(0, -20, 15), V(0, 1, 0)))
b = Part.makeBox(20, 15, 10)
shapes["fillet_box"] = b.makeFillet(2, b.Edges)
prof = Part.Face(Part.Wire([
    Part.LineSegment(V(2, 0, 0), V(8, 0, 0)).toShape(),
    Part.Arc(V(8, 0, 0), V(10, 0, 5), V(8, 0, 10)).toShape(),
    Part.LineSegment(V(8, 0, 10), V(2, 0, 10)).toShape(),
    Part.LineSegment(V(2, 0, 10), V(2, 0, 0)).toShape()]))
shapes["revolve_270"] = prof.revolve(V(0, 0, 0), V(0, 0, 1), 270)
c = Part.Wire(Part.makeCircle(5))
sq = Part.makePolygon([V(-4, -4, 10), V(4, -4, 10), V(4, 4, 10), V(-4, 4, 10), V(-4, -4, 10)])
shapes["loft"] = Part.makeLoft([c, sq], True, True)
bs = Part.BSplineCurve()
bs.interpolate([V(0, 0, 0), V(5, 3, 0), V(10, -2, 0), V(15, 0, 0)])
shapes["sweep_bspline"] = Part.Wire([bs.toShape()]).makePipeShell(
    [Part.Wire(Part.makeCircle(1, V(0, 0, 0), bs.tangent(bs.FirstParameter)[0]))], True, False)
spline = Part.BSplineCurve()
spline.interpolate([V(0, 0, 0), V(6, -2, 0), V(10, 3, 0), V(4, 8, 0), V(-2, 5, 0)], PeriodicFlag=True)
shapes["extrude_spline"] = Part.Face(Part.Wire([spline.toShape()])).extrude(V(0, 0, 8))
for name, s in shapes.items():
    s.exportStep("freecad_" + name + ".step")
