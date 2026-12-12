import json,sys
d=json.load(open(sys.argv[1]))
d['settings']['overrides']['operations']=[{"kind":k,"enabled":False,"tool_id":None,"cutting_speed":None,"feed_per_rev":None,"depth_of_cut":None} for k in sys.argv[3:]]
json.dump(d,open(sys.argv[2],'w'))
