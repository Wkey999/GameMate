package gamemate;

import java.nio.file.*;
import java.nio.charset.StandardCharsets;
import java.lang.management.ManagementFactory;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

/** Use only under an isolated LOCALAPPDATA. No Minecraft instance required. */
public final class BridgeReplay {
    public static void main(String[] args) throws Exception {
        String pid=ManagementFactory.getRuntimeMXBean().getName().split("@")[0];
        Path base=Paths.get(System.getenv("LOCALAPPDATA"));
        if (!base.getFileName().toString().equals("mc-replay")) throw new IllegalStateException("set temporary LOCALAPPDATA");
        Path file=base.resolve("GameJarvis/minecraft-v1/"+pid+".json");
        if(Bridge.due(false) || !Bridge.due(true)) throw new AssertionError("private world gate");
        for(int i=0;i<19;i++) if(Bridge.due(true)) throw new AssertionError("sampled early");
        if(!Bridge.due(true)) throw new AssertionError("missed tick");
        for(int sample=0;sample<2;sample++) {
            int expected=sample+1;
            Bridge.sample(args[0],-8.1,64,80.9,16,20,18,"minecraft:overworld",24001,"泥土",expected);
            boolean seen=false;
            for(int tries=0;tries<120 && !seen;tries++){
                Thread.sleep(20);
                if(!Files.exists(file)) continue;
                JsonObject json=new JsonParser().parse(new String(Files.readAllBytes(file),StandardCharsets.UTF_8)).getAsJsonObject();
                if(!json.get("pid").getAsString().equals(pid)||json.get("x").getAsInt()!=-9||json.get("time").getAsInt()!=1
                    || !json.get("item").getAsString().equals("泥土")) throw new AssertionError("sample");
                seen=json.get("count").getAsInt()==expected;
            }
            if(!seen) throw new AssertionError("sample timeout");
        }
        Files.copy(file,base.resolve("sample-"+args[0]+".json"),StandardCopyOption.REPLACE_EXISTING);
        Bridge.sampleV2(args[0],-8.1,64,80.9,16,20,18,"minecraft:overworld",24001,"泥土",4,
            "minecraft:plains","entity","苦力怕",14.0f,20.0f,27,"rain","盾牌",15);
        boolean seenV2=false;
        for(int tries=0;tries<120 && !seenV2;tries++){
            Thread.sleep(20);
            if(!Files.exists(file)) continue;
            JsonObject json=new JsonParser().parse(new String(Files.readAllBytes(file),StandardCharsets.UTF_8)).getAsJsonObject();
            seenV2=json.has("biome") && "minecraft:plains".equals(json.get("biome").getAsString())
                && "苦力怕".equals(json.get("target_name").getAsString())
                && json.get("xp_level").getAsInt()==27
                && "rain".equals(json.get("weather").getAsString());
        }
        if(!seenV2) throw new AssertionError("sampleV2 timeout");
        Bridge.due(false);
        for(int tries=0;tries<120 && Files.exists(file);tries++) Thread.sleep(20);
        if(Files.exists(file)) throw new AssertionError("world disconnect");
        System.out.println(args[0]+" OK: private world, 20 ticks, two updates, disconnect");
        System.exit(0);
    }
}
