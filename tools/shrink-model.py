import sys, onnx, numpy as np
from onnx import numpy_helper, TensorProto
# Store the large weights with half precision; the program widens them again when loading.
src,dst=sys.argv[1:3]
m=onnx.load(src)
print([ (i.name,[d.dim_value or d.dim_param for d in i.type.tensor_type.shape.dim]) for i in m.graph.input if i.name not in {x.name for x in m.graph.initializer}],[o.name for o in m.graph.output])
print(sorted({n.op_type for n in m.graph.node}))
new=[];n=0
for t in list(m.graph.initializer):
    a=numpy_helper.to_array(t)
    if t.data_type==TensorProto.FLOAT and a.size>256 and np.abs(a).max()<60000:
        h=numpy_helper.from_array(a.astype(np.float16),t.name+'_h')
        m.graph.initializer.remove(t); m.graph.initializer.append(h)
        new.append(onnx.helper.make_node('Cast',[t.name+'_h'],[t.name],to=TensorProto.FLOAT)); n+=1
names={x.name.removesuffix('_h') for x in m.graph.initializer}
for i in list(m.graph.input):
    if i.name in names: m.graph.input.remove(i)
for k,c in enumerate(new): m.graph.node.insert(k,c)
del m.graph.value_info[:]
m.doc_string=''
for x in m.graph.node: x.doc_string=''
onnx.save(m,dst); print(n,'tensors')
