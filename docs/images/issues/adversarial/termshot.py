#!/usr/bin/env python3
"""termshot.py in.txt out.png [title]: render a text file as a terminal-style PNG."""
import sys
import matplotlib; matplotlib.use('Agg'); import matplotlib.pyplot as plt
lines=open(sys.argv[1]).read().rstrip('\n').split('\n')
w=max(len(l) for l in lines); h=len(lines)
fig=plt.figure(figsize=(max(6,w*0.075),0.22*h+0.6),dpi=110); fig.patch.set_facecolor('#1e1e1e')
ax=fig.add_axes([0,0,1,1]); ax.axis('off')
if len(sys.argv)>3: lines=['$ '+sys.argv[3]]+lines
for i,l in enumerate(lines): ax.text(0.01,1-(i+0.8)/(len(lines)+0.5),l,family='monospace',fontsize=9,color='#9cdcfe' if i==0 and len(sys.argv)>3 else '#e0e0e0',transform=ax.transAxes)
fig.savefig(sys.argv[2],facecolor=fig.get_facecolor()); print(sys.argv[2])
