"""Generate Hoek's original abstract wallpapers, no external imagery.
Requires NumPy and Pillow. Coordinates are normalized to 2560×1440.
Output is deterministic and contains no text, logos, or photo material.
"""
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

W,H=2560,1440
OUT=Path(__file__).parent
X,Y=np.meshgrid(np.linspace(0,1,W,dtype=np.float32),np.linspace(0,1,H,dtype=np.float32))
rng=np.random.default_rng(744)
noise=rng.normal(0,.35,(H,W)).astype(np.float32)
def bg(base):
    light=np.exp(-((X-.66)**2*2.7+(Y-.30)**2*3.1))*5.0-2.7*Y
    return Image.fromarray(np.uint8(np.clip(np.array(base,dtype=np.float32)[None,None,:]+(light+noise)[...,None],0,255)), 'RGB')
def coords(poly):
    return [(round(x*W),round(y*H)) for x,y in poly]
def face(im, poly, dark, light, direction=(.75,-.35), strength=1):
    # Analytic affine light shaded into a precisely clipped architectural face.
    mask=Image.new('L',(W,H))
    ImageDraw.Draw(mask).polygon(coords(poly),fill=255)
    pts=np.array(poly)
    t=X*direction[0]+Y*direction[1]
    ext=pts[:,0]*direction[0]+pts[:,1]*direction[1]
    t=np.clip((t-ext.min())/max(ext.max()-ext.min(),.01),0,1)
    c=np.array(dark,dtype=np.float32)+t[...,None]*(np.array(light,dtype=np.float32)-dark)+(noise*strength)[...,None]
    im.paste(Image.fromarray(np.uint8(np.clip(c,0,255)),'RGB'),(0,0),mask)
def line(im, points, fill, width=1):
    ImageDraw.Draw(im).line(coords(points),fill=fill,width=width)
def shadow(im, poly, opacity=100, blur=46, offset=(.006,.018)):
    m=Image.new('L',(W,H))
    ImageDraw.Draw(m).polygon(coords([(x+offset[0],y+offset[1]) for x,y in poly]),fill=opacity)
    im.paste((7,7,9),(0,0,W,H),m.filter(ImageFilter.GaussianBlur(blur)))
def save(im,name):
    im.save(OUT/(name+'.jpg'),quality=87,optimize=True,progressive=True,subsampling=0)
# 01. Folded basalt. Full-bleed angular architectural planes, bright lines restrained.
im=bg((25,25,27))
shadow(im,[(.52,0),(.72,0),(1,.58),(1,1),(.72,1),(.40,.50)],150,42,(-.02,.04))
face(im,[(.52,0),(.72,0),(1,.58),(1,1),(.72,1),(.40,.50)],
     (23,23,25),(51,49,47),(.20,-.90))
face(im,[(.72,0),(1,0),(1,.58)],(28,27,29),(43,42,43),(.6,.35))
face(im,[(.40,.50),(.72,1),(.52,1),(.20,.50),(.32,0),(.52,0)],
     (23,23,25),(39,40,42),(.8,-.25))
face(im,[(.52,0),(.40,.50),(.20,.50),(.32,0)],(35,34,36),(29,29,30),(-.2,.9))
face(im,[(.40,.50),(.20,.50),(.52,1),(.72,1)],(18,18,21),(32,31,34),(.85,.4))
line(im,[(.52,0),(.40,.50),(.72,1)],(82,71,58),3)
line(im,[(.72,0),(1,.58)],(70,65,57),2)
line(im,[(.20,.50),(.40,.50)],(49,47,45),2)
face(im,[(.72,.996),(1,.996),(1,1),(.72,1)],(63,52,40),(89,73,53))
save(im,'graphite')
# 02. Recessed amber: quiet charcoal facade with a thin bronze plane inside the incision.
im=bg((26,25,24))
shadow(im,[(.46,.06),(.90,.06),(.90,.94),(.46,.94)],150,42)
face(im,[(.46,.06),(.90,.06),(.90,.94),(.46,.94)],(26,25,25),(49,47,44),(-.4,.85))
face(im,[(.46,.06),(.90,.06),(.81,.17),(.52,.17)],(37,34,31),(67,59,48),(.9,-.3))
face(im,[(.90,.06),(.90,.94),(.81,.81),(.81,.17)],(16,16,17),(39,36,32),(0,-1))
face(im,[(.46,.94),(.90,.94),(.81,.81),(.52,.81)],(18,17,17),(39,34,30),(.55,-.4))
face(im,[(.46,.06),(.52,.17),(.52,.81),(.46,.94)],(24,22,22),(49,45,40),(-.5,-.4))
face(im,[(.52,.17),(.81,.17),(.81,.81),(.52,.81)],(18,17,16),(27,25,23),(.7,-.4))
face(im,[(.77,.17),(.81,.17),(.81,.81),(.77,.74)],(86,61,39),(152,111,67),(.25,-1))
face(im,[(.52,.81),(.81,.81),(.77,.74),(.56,.74)],(44,34,25),(91,64,39),(.8,-.35))
line(im,[(.77,.17),(.77,.74)],(175,133,81),2)
line(im,[(.46,.06),(.46,.94)],(64,58,51),1)
save(im,'amber')
# 03. Monolith: orthogonal, offset architectural block with narrow illuminated joint.
im=bg((23,23,26))
face(im,[(0,.79),(1,.79),(1,1),(0,1)],(19,19,21),(31,30,31),(.7,-.2))
line(im,[(0,.79),(1,.79)],(36,35,34),1)
shadow(im,[(.40,.82),(.74,.87),(.98,.80),(.66,.75)],170,52,(.03,.024))
front=[(.56,.19),(.76,.19),(.76,.83),(.56,.83)]
top=[(.56,.19),(.64,.12),(.84,.12),(.76,.19)]
side=[(.76,.19),(.84,.12),(.84,.76),(.76,.83)]
face(im,top,(44,43,43),(66,63,59),(.7,-.5))
face(im,front,(27,27,29),(49,46,43),(.5,-1))
face(im,side,(17,17,19),(31,30,29),(.1,-.8))
# Companion slab set in front, with an amber reveal rather than a bright accent panel.
face(im,[(.48,.33),(.60,.33),(.60,.87),(.48,.87)],(29,28,30),(51,48,44),(.5,-.75))
face(im,[(.48,.33),(.52,.28),(.64,.28),(.60,.33)],(44,43,42),(68,64,57),(.6,-.6))
face(im,[(.60,.33),(.64,.28),(.64,.82),(.60,.87)],(21,20,20),(35,33,30),(.4,-.8))
face(im,[(.64,.28),(.646,.28),(.646,.81),(.64,.82)],(73,51,32),(126,94,58),(0,-1))
line(im,[(.56,.19),(.76,.19),(.76,.83)],(72,66,59),1)
line(im,[(.48,.33),(.60,.33),(.60,.87)],(66,62,55),1)
save(im,'monolith')
