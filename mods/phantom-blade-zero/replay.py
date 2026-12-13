"""Runs the shipped Lua with fake UE objects and disposable, in-memory files."""
import sys, json
from pathlib import Path

base=Path(__file__).resolve().parent
if len(sys.argv)>1:
    sys.path.insert(0,sys.argv[1])
from lupa.lua54 import LuaRuntime
lua=LuaRuntime(unpack_returned_tuples=True)
lua.execute(r'''
local onThread=false
writes=0
now=1710000000
reads=0
request=nil
os.getenv=function(k) assert(k=="LOCALAPPDATA");return "fixture" end
os.time=function() return now end
io.open=function(file,mode)
    assert(not onThread)
    if mode=="rb" then
        assert(file=="fixture\\GameJarvis\\pbz-v1.request")
        if not request then return nil end
        return {read=function()return request end, close=function()end}
    end
    assert(mode=="wb" and file=="fixture\\GameJarvis\\pbz-v1.json")
    return {write=function(_,s) writes=writes+1;packet=s end,close=function()end}
end
LoopAsync=function(ms,callback)assert(ms==400);poll=callback end
ExecuteInGameThread=function(fn) onThread=true;fn();onThread=false end
NotifyOnNewObject=function(path,fn)notify=fn end
function obj(name)
    return {GetFullName=function()return name end,IsValid=function(self)return not self.invalid end,
        GetWorld=function()return world end}
end
world=obj("World /Game/PBZ_Ximeng_WP.PBZ_Ximeng_WP")
FName=function(s) assert(onThread);return s end
slots=0
scans=0
function actor(name,hp)
    local p=obj(name)
    p.K2_GetActorLocation=function()return {X=121,Y=-42,Z=980}end
    local asc=obj("asc")
    p.GetComponentByClass=function()return asc end
    asc.GetOwner=function()return p end
    local set=obj("attributes")
    set.Health=hp;set.Health_Max=1000;set.Shachi=30;set.Shachi_Max=120
    set.GetPropertyValue=function(self,key)return {CurrentValue=self[key]}end
    asc.GetAttributeSet=function() return set end
    p.stats=set
    return p
end
function bar(name,hp)
    local b=obj(name)
    b.Character=actor(name.."actor",hp)
    b.GetVisibility=function(self)return self.hidden and 2 or 0 end
    b.GetRenderOpacity=function()return 1 end
    b.GetPropertyValue=function(self,n)return self[n] end
    return b
end
controller=obj("controller")
pawn=actor("hero",620)
local wc=obj("component")
wc.GetOwner=function()return pawn end
component=wc
wc.GetCurrentWeaponIndex=function(_,tag,pending)
    assert(onThread and pending==false)
    slots=slots+1
    return tag.TagName=="Weapon.Slot.Main" and 0 or 1
end
wc.GetSlotWeapon=function(_,tag,i,out)
    assert(onThread)
    if i==0 then out.WeaponConfig={ObjectPointer=obj("asset.Weapon_Hun_PoJun")}
    elseif tag.TagName=="Weapon.Slot.ShaChi" then out.WeaponConfig=obj("asset.Weapon_ThunderSpear") end
end
pawn.GetPropertyValue=function(_,k)assert(k=="Character Weapons Component");return wc end
controller.K2_GetPawn=function()return pawn end
controller.IsLocalPlayerController=function()return true end
StaticFindObject=function(path)assert(onThread);return obj(path)end
FindFirstOf=function(name)assert(onThread and name=="PBZPlayerController");reads=reads+1;return controller end
first=bar("one",780)
first.BossName=obj("widget")
first.BossName.GetText=function()return {ToString=function() return "鬼差高手：斩骑" end} end
FindAllOf=function(name)assert(onThread and name=="WB_BossHPBar_C");scans=scans+1;return {first} end
''')
lua.execute((base/'GameMatePBZ/Scripts/main.lua').read_text(encoding="utf8"))
g=lua.globals()
def step(code=""):
    lua.execute(code+';assert(not poll())')
step()
assert g.reads==0 and g.writes==0
step('request="44-1710000000000 1710000000"')
assert g.slots==0
step('request="44-1710000000000 1710000000 1710000000001";second=bar("two",333);notify(second);pawn.stats.Health=220')
one=json.loads(g.packet)
assert one['player']['hp']==620 and len(one['bosses'])==1
assert one['level']=='PBZ_Ximeng_WP' and 'gear' not in one and one['bosses'][0]['label']=='鬼差高手：斩骑'
assert one['xyz']==[121,-42,980] and one['player']['shachi']==[30,120]
step('first.hidden=true;second.Character.stats.Health=0')
two=json.loads(g.packet)
assert len(two['bosses'])==2 and two['player']['hp']==220
assert two['gear']==dict(nonce=1710000000001,main='Weapon_Hun_PoJun',shadow='Weapon_ThunderSpear')
assert g.slots==2
step('world=obj("map2");pawn=actor("hero2",480)')
end=json.loads(g.packet)
assert len(end['bosses'])==1 and end['bosses'][0]['hp']==0
step()
assert json.loads(g.packet)['epoch']==2
assert 'gear' not in json.loads(g.packet) and 'level' not in json.loads(g.packet)
assert g.slots==2 and g.scans==2
step('request="44-1710000000000 1710000000 1710000000002";first.hidden=false;first.BossName.GetText=function()error("missing text")end')
step()
assert json.loads(g.packet)['gear']==dict(nonce=1710000000002)
assert json.loads(g.packet)['player']['hp']==480 and 'label' not in json.loads(g.packet)['bosses'][0]
step('request="44-1710000000000 1710000000"')
lua.execute('for i=1,1500 do poll() end')
assert g.slots==2 and g.scans==2 and 'gear' not in json.loads(g.packet)
print("PASS: level, name, one equipment request, world reset, missing methods, 1500 idle ticks without new scans or slot reads")
step('pawn.GetPropertyValue=function()return component end;component.GetOwner=function()return first.Character end;request="44-1710000000000 1710000000 1710000000003"')
step()
assert g.slots==2 and json.loads(g.packet)['gear']==dict(nonce=1710000000003)
step('component.GetOwner=function()return pawn end;request="44-1710000000000 1710000000 1709999900000"')
step()
assert g.slots==2 and 'gear' not in json.loads(g.packet)
step('request="44-1710000000000 1710000000 1710000000004";component.GetCurrentWeaponIndex=function()return -1 end')
step()
assert json.loads(g.packet)['gear']==dict(nonce=1710000000004)
step('first.BossName.GetSynchronizedText=function()return {ToString=function()return "<bad>" end}end')
step()
assert 'label' not in json.loads(g.packet)['bosses'][0]
print("PASS: wrong component owner, expired nonce, missing slot, unsafe widget text")
writes=g.writes
step('now=now+6')
assert g.writes==writes
step('request="invalid"')
assert g.writes==writes
step('request="90-1710000006000 1710000006";pawn.stats.Health_Max=0')
step()
assert g.writes==writes
if len(sys.argv)>2:
    Path(sys.argv[2]).write_text(json.dumps(two),encoding="utf8")
print("PASS: startup, private heartbeat, game-thread isolation, double, hidden, zero, world, expired, malformed, invalid max")
