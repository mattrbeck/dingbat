#!/usr/bin/env python3
# incl.py <dir>... [--apply]: `for x in a..=b {` -> exclusive range where b is a literal or ends in `- 1`.
# LLVM does not turn inclusive-range loops into memset/vector code. Prints the loops it leaves.
import sys,re,os
apply='--apply' in sys.argv; dirs=[a for a in sys.argv[1:] if not a.startswith('--')]
LIT=re.compile(r'^(0x[0-9A-Fa-f_]+|[0-9][0-9_]*)((?:u|i)(?:8|16|32|64|size))?$')
MAXV={'u8':255,'u16':65535,'i8':127,'i16':32767}
def top_ok(s):
    d=0; i=0
    while i<len(s):
        c=s[i]
        if c in '([': d+=1
        elif c in ')]': d-=1
        elif d==0 and (c in '&|^<>=' ): return False
        i+=1
    return True
def conv(end):
    m=LIT.match(end)
    if m:
        txt,suf=m.group(1),m.group(2) or ''
        v=int(txt.replace('_',''),0)
        if suf in MAXV and v>=MAXV[suf]: return None
        if txt.startswith('0x'):
            body=txt[2:]; up=body.upper()==body; w=len(body.replace('_',''))
            n=format(v+1,'X' if up else 'x').rjust(w,'0'); return '0x'+n+suf
        return str(v+1)+suf
    if end.endswith(' - 1') and top_ok(end[:-4]): return end[:-4]
    return None
left=[]; n=0
for d in dirs:
    for root,_,fs in os.walk(d):
        for f in fs:
            if not f.endswith('.rs'): continue
            p=os.path.join(root,f); src=open(p).read().split('\n'); ch=False
            for i,l in enumerate(src):
                m=re.match(r'^(\s*(?:\'[a-z_0-9]+: )?for .+? in )(.+?)\.\.=(.+) \{$',l)
                if not m: continue
                if re.search(r'\)\.(rev|step_by)\(',l) or m.group(2).lstrip().startswith('('):
                    m2=re.match(r'^(\s*(?:\'[a-z_0-9]+: )?for .+? in \()(.+?)\.\.=(.+?)\)(\.(?:rev|step_by)\(.*\)) \{$',l)
                    if not m2: left.append((p,i+1,l.strip())); continue
                    e=conv(m2.group(3))
                    if e is None: left.append((p,i+1,l.strip())); continue
                    src[i]=f"{m2.group(1)}{m2.group(2)}..{e}){m2.group(4)} {{"; ch=True; n+=1; continue
                e=conv(m.group(3))
                if e is None: left.append((p,i+1,l.strip())); continue
                src[i]=f"{m.group(1)}{m.group(2)}..{e} {{"; ch=True; n+=1
            if ch and apply: open(p,'w').write('\n'.join(src))
print(f"converted {n}; left {len(left)}")
for p,i,l in left: print(f"  {p}:{i}: {l[:110]}")
