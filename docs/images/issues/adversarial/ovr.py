import json,sys
d=json.load(open(sys.argv[1])); kind,field,val=sys.argv[3],sys.argv[4],float(sys.argv[5])
o={"kind":kind,"enabled":True,"tool_id":None,"cutting_speed":None,"feed_per_rev":None,"depth_of_cut":None}; o[field]=val
d['settings']['overrides']['operations']=[o]
json.dump(d,open(sys.argv[2],'w'))
