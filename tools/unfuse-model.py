"""Turns a model with whole-number arithmetic into one that calculates with normal numbers
but still stores its weights as single bytes. The runtime does not know the original steps.

    python unfuse-model.py IN.onnx OUT.onnx
"""
import sys, numpy as np, onnx
from onnx import helper, numpy_helper as nh

m = onnx.load(sys.argv[1])
g = m.graph
init = {t.name: t for t in g.initializer}
val = lambda n: nh.to_array(init[n])
nodes, new, same = [], {}, {}
real = lambda n: same.get(n, n)


def weight(name, scale, zero):
    """A stored tensor as normal numbers: large ones are widened when the model runs."""
    out = name + "_f"
    if out in new:
        return out
    a, s, z = val(name), val(scale), val(zero)
    if a.size > 2000:
        for t in (name, scale, zero):
            new[t] = init[t]
        new[out] = None
        nodes.append(helper.make_node("DequantizeLinear", [name, scale, zero], [out], axis=0))
    else:
        shape = (-1,) + (1,) * (a.ndim - 1) if s.size > 1 else ()
        v = (a.astype(np.float32) - z.reshape(shape).astype(np.float32)) * s.reshape(shape)
        new[out] = nh.from_array(v.astype(np.float32), out)
    return out


def number(name, scale, zero):
    return weight(name, scale, zero) if name in init else real(name)


for n in g.node:
    i, o = list(n.input), list(n.output)
    if n.op_type in ("QuantizeLinear", "DequantizeLinear"):
        if i[0] in init:
            same[o[0]] = weight(i[0], i[1], i[2])
        else:
            same[o[0]] = real(i[0])
    elif n.op_type in ("QLinearMul", "QLinearAdd"):
        nodes.append(helper.make_node(n.op_type[7:], [number(*i[:3]), number(*i[3:6])], o))
    elif n.op_type == "QLinearConv":
        x = [real(i[0]), weight(*i[3:6])]
        if len(i) > 8 and i[8]:
            b = val(i[8]).astype(np.float32) * val(i[1]) * val(i[4])
            new[i[8] + "_f"] = nh.from_array(b.astype(np.float32), i[8] + "_f")
            x.append(i[8] + "_f")
        c = helper.make_node("Conv", x, o)
        c.attribute.extend(n.attribute)
        nodes.append(c)
    elif n.op_type == "QLinearMatMul":
        nodes.append(helper.make_node("MatMul", [number(*i[:3]), number(*i[3:6])], o))
    else:
        for x in i:
            if x in init:
                new[x] = init[x]
        n.input[:] = [real(x) for x in i]
        nodes.append(n)
last = g.output[0].name
if last in same:
    nodes.append(helper.make_node("Identity", [same[last]], [last]))
del g.node[:], g.initializer[:], g.value_info[:]
g.node.extend(nodes)
g.initializer.extend(t for t in new.values() if t is not None)
for i in [i for i in g.input if i.name in init]:
    g.input.remove(i)
del m.opset_import[:]
m.opset_import.append(helper.make_opsetid("", 13))
onnx.save(m, sys.argv[2])
print(sorted({n.op_type for n in nodes}), len(nodes))
