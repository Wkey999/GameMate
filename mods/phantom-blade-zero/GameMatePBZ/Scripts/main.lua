-- GameMate 2.2.3, single-player PBZ. Only read gameplay properties on the game thread.
-- No input handlers, gameplay changes, frame hooks, native helper or network.
local root = os.getenv("LOCALAPPDATA")
if not root then return end
local prefix = root .. "\\GameJarvis\\pbz-v1."
local controller, componentClass, attributesClass
local widgets = {}
local session, seq, pending, ready = "", 0, false, nil
local worldKey, pawnKey, epoch, actorNumber, actors = "", "", 0, 0, {}
local function valid(x) return x and x:IsValid() end
local function key(x) return x:GetFullName() end
local function remember(bar)
    if not valid(bar) then return end
    local id = key(bar)
    local count = 0
    for k,v in pairs(widgets) do
        if not valid(v) then widgets[k]=nil else count=count+1 end
    end
    if count<8 then widgets[id]=bar end
end

local bossPath = "/Game/PBZContent/UI/Hud/WB_BossHPBar.WB_BossHPBar_C"
-- Existing instances are picked up once per world. New bars arrive by notification.
pcall(NotifyOnNewObject, bossPath, function(o) pcall(remember,o) end)

local function pair(set, field)
    local v = set:GetPropertyValue(field).CurrentValue
    local m = set:GetPropertyValue(field.."_Max").CurrentValue
    if type(v)~="number" or type(m)~="number" or not (m>0 and m<=100000000 and v>=0 and v<=m) then return end
    return math.floor(v+0.5), math.max(1,math.floor(m+0.5))
end

local function optional(fn,...)
    local ok,v=pcall(fn,...)
    if ok then return v end
    return nil
end

local function objectId(o)
    if not valid(o) then return end
    local name=optional(function() return o:GetFName():ToString() end)
    if type(name)~="string" then name=key(o):match("%.([%w_]+)$") end
    if name and #name<=80 and name:match("^[%w_]+$") then return name end
end

local function bossName(bar)
    local label=bar:GetPropertyValue("BossName")
    if not valid(label) then return end
    local text=optional(function() return label:GetSynchronizedText():ToString() end)
    if not text or text=="" then text=label:GetText():ToString() end
    if type(text)~="string" or #text>96 or text:find('[%c"\\<>]') then return end
    text=text:gsub("%s+","")
    if #text>0 then return text end
end

-- TScriptInterface layout variants used by UE4SS. Never load an asset or
-- enumerate inventory. Only query the selected index on the controlled pawn.
local function selected(wc,slot)
    local tag={TagName=FName("Weapon.Slot."..slot)}
    local i=wc:GetCurrentWeaponIndex(tag,false)
    if i~=0 and i~=1 then return end
    local out={}
    if wc:GetSlotWeapon(tag,i,out)==false then return end
    local v=out.WeaponConfig
    if v==nil then return end
    v=optional(function() return v:get() end) or v
    return optional(objectId,v) or optional(function() return objectId(v.ObjectPointer) end)
        or optional(function() return objectId(v:GetObject()) end)
end
local function equipment(pawn)
    local wc=pawn:GetPropertyValue("Character Weapons Component")
    if not valid(wc) or not valid(wc:GetOwner()) or key(wc:GetOwner())~=pawnKey then return "" end
    local main=optional(selected,wc,"Main")
    local shadow=optional(selected,wc,"ShaChi")
    return (main and ',"main":"'..main..'"' or "")..(shadow and ',"shadow":"'..shadow..'"' or "")
end
local level,lastNonce,gear,gearAt,gearSession
local function read(actor, id, label)
    local asc = actor:GetComponentByClass(componentClass)
    if not valid(asc) or key(asc:GetOwner())~=key(actor) then return nil end
    local set = asc:GetAttributeSet(attributesClass)
    if not valid(set) then return nil end
    local hp,max = pair(set,"Health")
    if not hp then return nil end
    local fields={string.format('"id":%d,"hp":%d,"max":%d',id,hp,max)}
    for _,axis in ipairs({"Shachi","Shield"}) do
        local ok,value,cap=pcall(pair,set,axis)
        if ok and value then
            fields[#fields+1]=string.format('"%s":[%d,%d]',axis:lower(),value,cap)
        end
    end
    if label then fields[#fields+1]='"label":"'..label..'"' end
    return "{"..table.concat(fields,",").."}"
end

local function boss(bar,pawn)
    if not valid(bar) or key(bar:GetWorld())~=worldKey then return end
    local visibility=bar:GetVisibility()
    if visibility==1 or visibility==2 or bar:GetRenderOpacity()<=0 then return end
    local known,show=pcall(function() return bar:GetPropertyValue("WantToShow") end)
    if known and show==false then return end
    local actor=bar:GetPropertyValue("Character")
    if not valid(actor) or key(actor:GetWorld())~=worldKey or key(actor)==key(pawn) then return end
    local k=key(actor)
    if not actors[k] then actorNumber=actorNumber+1;actors[k]=actorNumber end
    return read(actor,actors[k],optional(bossName,bar)), k
end

local function snapshot(token,nonce)
    if not valid(controller) then controller=FindFirstOf("PBZPlayerController") end
    if not valid(controller) or not controller:IsLocalPlayerController() then controller=nil;return end
    local pawn=controller:K2_GetPawn()
    if not valid(pawn) then return end
    local world=pawn:GetWorld()
    if not valid(world) or key(world)~=key(controller:GetWorld()) then return end
    if not valid(componentClass) then componentClass=StaticFindObject("/Script/GameplayAbilities.AbilitySystemComponent") end
    if not valid(attributesClass) then attributesClass=StaticFindObject("/Script/CharacterBasics.BasicAttributeSet") end
    if not valid(componentClass) or not valid(attributesClass) then return end
    if worldKey~=key(world) or pawnKey~=key(pawn) then
        worldKey,pawnKey,epoch,actors=key(world),key(pawn),epoch+1,{}
        level=optional(objectId,world)
        gear=nil
        widgets={}
        local ok, existing=pcall(FindAllOf,"WB_BossHPBar_C")
        if ok and existing then for _,bar in ipairs(existing) do pcall(remember,bar) end end
    end
    local player=read(pawn,0)
    if not player then return end
    local p=pawn:K2_GetActorLocation()
    local bosses,seen={},{}
    for k,b in pairs(widgets) do
        local ok,data,name=pcall(boss,b,pawn)
        if not ok or not valid(b) then widgets[k]=nil
        elseif data and not seen[name] then
            bosses[#bosses+1]=data;seen[name]=true
            if #bosses>=3 then break end
        end
    end
    seq=seq+1
    local extra=level and ',"level":"'..level..'"' or ""
    if nonce and (lastNonce~=nonce or token~=gearSession) then
        lastNonce,gearAt,gearSession=nonce,seq,token
        gear=',"gear":{"nonce":'..nonce..(optional(equipment,pawn) or "")..'}'
    end
    if gear and nonce and token==gearSession and seq-gearAt<=2 then extra=extra..gear end
    return string.format('{"bridge":2,"session":"%s","seq":%d,"epoch":%d,"at":%d,"player":%s,"xyz":[%.0f,%.0f,%.0f],"bosses":[%s]%s}',
        token,seq,epoch,os.time(),player,p.X,p.Y,p.Z,table.concat(bosses,","),extra)
end

local misses=0
local function poll()
    -- All filesystem work stays in LoopAsync. Accept only a fresh, fixed-format heartbeat.
    local f=io.open(prefix.."request","rb")
    local challenge=f and f:read(96)
    if f then f:close() end
    local token,stamp,nonce
    if challenge then
        token,stamp=challenge:match("^(%d+%-%d+) (%d+)$")
        if not token then
            token,stamp,nonce=challenge:match("^(%d+%-%d+) (%d+) ([1-9]%d+)$")
            if nonce and (#nonce~=13 or math.abs(os.time()-tonumber(nonce)/1000)>2) then nonce=nil end
        end
    end
    if not token or math.abs(os.time()-tonumber(stamp))>4 then
        ready=nil; session=""; return
    end
    if token~=session then ready=nil;session=token;misses=0 end
    if ready then
        local out=io.open(prefix.."json","wb")
        if out then out:write(ready);out:close() end
        ready=nil
    end
    if pending then return end
    if misses>0 then misses=misses-1;return end
    pending=true
    local queued=pcall(ExecuteInGameThread,function()
        local ok, data=pcall(snapshot,token,nonce)
        if token==session and ok and data then ready=data
        elseif not ok or not data then misses=3;controller=nil end
        pending=false
    end)
    if not queued then pending=false end
end
LoopAsync(400,function()
    local ok=pcall(poll)
    if not ok then pending=false; ready=nil end
    return false
end)
print("[GameMatePBZ] 2.2.3 read-only companion ready\n")
