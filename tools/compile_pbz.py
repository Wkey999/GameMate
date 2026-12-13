"""Compile the reviewed Chinese PBZ pack. Run with python -X utf8 tools/compile_pbz.py <pack> <wiki>."""
from pathlib import Path
import csv, json, re, sys
from urllib.parse import urlparse

root, wiki = map(Path, sys.argv[1:])
out = Path(__file__).resolve().parents[1] / 'crates/jarvis-core/src/pipeline/pbz_wiki.json'
tables = {}
for i in range(1,10):
    path, = root.glob(f'{i:02d}_*.csv')
    with path.open(encoding='utf-8-sig', newline='') as f:
        header, *rows = csv.reader(f)
    if not all(len(r)==len(header) for r in rows):
        raise ValueError(path.name)
    tables[i] = [[s.strip() for s in r] for r in rows]
src = {r[0]:r for r in tables[1]}
cards = {}
refs = {}
def card(key,kind,name,aliases,ids,**fields):
    if key in cards: raise ValueError(key)
    ids = list(dict.fromkeys(x for x in ids.split('|') if x and x!='S042'))
    for s in ids:
        r = src[s]
        url = r[4].split('|')[0].strip()
        if urlparse(url).scheme!='https' or not urlparse(url).hostname:
            raise ValueError(s)
        refs[s] = [r[2],url]
    aliases = list(dict.fromkeys(a for a in [name,*aliases] if a))
    cards[key] = dict(kind=kind,name=name,aliases=aliases,refs=ids,**{k:v for k,v in fields.items() if v})
    return cards[key]

# Coalesce aliases and phase labels, without conflating identity spoilers or adding a boss for each bar.
boss = {}
for r in tables[2]:
    if r[1]=='能力节点' or '真实身份' in r[-1] or '身份反转' in r[-1]: continue
    key = r[8] if r[0] in {'B004','B009','B016','B018','B019','B023'} else r[0]
    boss.setdefault(key,[]).extend([r[2],*r[3].split('|')])
boss['B002'] += ['三张脸的魔偶','三面魔偶']
enc = {r[1]:r for r in tables[3]}
for k,names in boss.items():
    r = enc.get(k)
    fields = {}
    if r:
        fields.update(location='，'.join([r[5],r[6].split('；')[0]]),chapter=r[4],
                      tactic=r[13],encounter=r[0])
    if k in ('B006','B007'):
        fields.update(encounter='E004', location='陆家村地区，人偶试验场',note='沐小葵同场护卫，单独显示血条。')
    if k=='B005':
        fields.update(tactic='双护卫都在时，先盯铁鬼，注意玉妖的位置。沐小葵退场不代表打赢。',
                      conflict='隐藏阶段有四条缎带和五条红丝带记忆两种说法，先看你的任务日志，暂时不能确定数量。')
    if k=='B002':
        fields.update(conflict='掉落资料有冲突，三头小娃娃、炽刃和凝霜混沌都有记载，得看这一场的奖励结算。')
    if k=='B003': fields.update(note='献祭之蛇是白赤练的阶段称呼，不能据此多算一个首领。')
    if k=='B013': fields.update(note='磷火意识是火流星的阶段称呼。')
    if k=='B008': fields.update(note='撕裂锯轮是荒行子的另一称呼。')
    if k=='B010': fields.update(note='钢刃、寒冰和混沌对应玉琮的不同形态。')
    if k=='B011': fields.update(note='六绝凶镰是追命的阶段称呼，掉落要区分序章和后续遭遇。')
    if k=='B012': fields.update(note='只确认金面具黑衣人的显示名，身份暂未核实。')
    card(k,'boss',names[0],names[1:],r[16] if r else 'S001',**fields)
slots = {r[0]:r[3] for r in tables[5]}
for r in tables[4]:
    i,name = r[:2]
    if i in ('I009','I022'): continue  # same catalog entries as I001 / I034
    fields = dict(slot=slots.get(r[3]),category=r[2],effect=r[6],stats=r[5],limit=r[9],obtain=r[11],note=r[12])
    if i=='I010':
        fields.update(stats='',conflict='残钢刃的属性数值存在版本冲突，请以当前强化等级的物品面板为准。')
    if i=='I034': fields.update(note='简中名称待核对。')
    if i=='I008': fields.update(obtain='悲泣溪谷的追命后续战，序章首次遭遇不算。')
    if i=='I026': fields.update(note='资料标注 1.0304629 补丁后仅对召唤类生效。')
    card(i,'item',name,[],r[13],**fields)
# Only use an exact, unique name and a compatible slot to complete missing joins.
groups = {}
for r in tables[7]:
    slot = 'SL005' if r[2]=='能力' else r[2]
    name = re.sub(r' \d+级$', '', r[5])
    if slot=='SL005':
        matches = [a for a in tables[2] if a[1]=='能力节点' and name in a[2:4]]
        node, = matches
        ref = node[0]
        if ref not in cards:
            card(ref,'ability',node[2],[node[3]],node[9],effect=r[6],note='无界容量与无量容量的写法待界面核对。' if ref=='B020' else '')
    else:
        ref, = [i for i,c in cards.items() if c['kind']=='item' and c['name']==name and c.get('slot')==slots[slot]]
        if r[4] and r[4]!=ref: raise ValueError(r)
    groups.setdefault(r[0],[]).append([slots[slot],r[3],ref,r[5],r[7]=='是'])
# Source remapping follows the named evidence in the rows. The pack's older S015/S016
# point to Baidu and a patch, not the named build guides.
plans = {'P001':('流血流',['前期流血','流血套'],'S023|S024'),
         'P002':('吸血流',['斩马刀吸血套','吸血套'],'S002'),
         'P003':('召唤流',['人偶流','召唤套'],'S027|S016'),
         'P004':('破防流',['破盾流','破防套'],'S023')}
for r in tables[6]:
    k=r[0]
    name,aliases,sources=plans[k]
    card(k,'plan',name,aliases,sources,parts=groups[k],note='社区配装仅供参考，未核实全部槽位。',goal=r[2],cost=r[6])
for r in tables[5]:
    card(r[0],'slot',r[3]+'槽',[r[3]+'栏'],{'SL002':'S026|S023','SL005':'S028'}.get(r[0],'S023|S024'),
         effect=r[9],count=r[6])
md=(root/'10_地图任务与覆盖率.md').read_text(encoding='utf-8-sig')
areas=[s.strip('|').split('|') for s in md.split('## 二')[0].splitlines() if s.startswith('|')][2:]
for n,row in enumerate(areas):
    zone,alt,chapter,poi = [x.strip() for x in row[:4]]
    card(f'M{n:02d}','map',zone,[zone.removesuffix('地区'),chapter,*[x.strip() for x in alt.split('/')]],'S001|S031',chapter=chapter,location=poi)
for key,ids in {'B001':['I001'],'B003':['I013'],'B005':['I015'],'B006':['I016'],'B011':['I008'],'B013':['I017'],'B017':['I003'],'B010':['I014'],'B015':['I021']}.items():
    cards[key]['drops'] = [cards[i]['name'] for i in ids]
    cards[key]['refs']=list(dict.fromkeys(cards[key]['refs']+['S010']))
for r in tables[3]:
    if r[1] not in cards: raise ValueError(r[0])
assert all(not r[6] for r in tables[2]), 'review new public IDs separately'
payload = dict(cards=cards,sources=refs)
out.write_text(json.dumps(payload,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
wiki.mkdir(parents=True,exist_ok=True)
labels={'boss':'首领与同场角色','item':'物品','plan':'配装','ability':'能力','slot':'槽位','map':'地图'}
index=['# 影之刃零 · GameMate 本地 Wiki','','依据采集包离线生成。攻略只能作参考，不能说明当前存档、穿戴或胜负。',
       f'主表共 {sum(map(len,tables.values()))} 行，按名称与关联整理为 {len(cards)} 张卡。来源标签沿用采集包，未逐条复核原文。']
for kind,label in labels.items():
    index+=['','## '+label,'']
    for i,c in cards.items():
        if c['kind']!=kind: continue
        index.append(f"- [{c['name']}]({i}.md)")
        page=['# '+c['name'],'','[目录](README.md)','']
        for key,k in [('aliases','名称'),('encounter','遭遇'),('chapter','章节'),('location','地点或地标'),('tactic','社区打法'),('drops','掉落线索'),('slot','槽位'),('count','数量'),('category','类别'),('effect','效果'),('stats','属性'),('limit','限制'),('obtain','获取'),('goal','目标'),('cost','代价'),('note','说明'),('conflict','待核实')]:
            if v:=c.get(key): page+=[f"**{k}**　"+('、'.join(v) if isinstance(v,list) else v),'']
        for slot,order,j,name,required in c.get('parts',[]):
            page.append(f"- {slot} {order}　[{name}]({j}.md)　"+('必选' if required else '可选'))
        for j,d in cards.items():
            if i!=j and (c.get('encounter') and c.get('encounter')==d.get('encounter') or c['name'] in d.get('drops',[]) or d['name'] in c.get('drops',[]) or any(part[2]==i for part in d.get('parts',[]))):
                page.append(f"- 关联 [{d['name']}]({j}.md)")
        page+=['','## 资料线索','']+[f'- [{refs[s][0]}]({refs[s][1]})' for s in c['refs']]
        (wiki/(i+'.md')).write_text('\n'.join(page)+'\n',encoding='utf-8')
(wiki/'README.md').write_text('\n'.join(index)+'\n',encoding='utf-8')
print(len(cards),len(refs),sum(map(len,groups.values())),out.stat().st_size)
