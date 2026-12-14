package gamemate;

import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.minecraft.class_1309;
import net.minecraft.class_239;
import net.minecraft.class_3965;
import net.minecraft.class_3966;

public final class FabricEntry implements ClientModInitializer {
    @Override public void onInitializeClient() {
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            try {
                var server=client.method_1576();
                var player=client.field_1724;
                if (!Bridge.due(player!=null && server!=null && !server.method_3860())) return;
                var world=player.method_73183();
                var stack=player.method_6047();
                var offhand=player.method_6079();
                String biome = world.method_23753(player.method_24515()).method_40230()
                    .map(k -> k.method_29177().toString()).orElse("");
                String weather = world.method_8546() ? "thunder" : (world.method_8419() ? "rain" : "clear");
                String targetKind = "";
                String targetName = "";
                Float targetHp = null;
                Float targetMaxHp = null;
                class_239 hit = client.field_1765;
                if (hit instanceof class_3965 bhr && hit.method_17783() == class_239.class_240.field_1332) {
                    targetKind = "block";
                    targetName = world.method_8320(bhr.method_17777()).method_26204().method_9518().getString();
                } else if (hit instanceof class_3966 ehr) {
                    targetKind = "entity";
                    var entity = ehr.method_17782();
                    targetName = entity.method_5476().getString();
                    if (entity instanceof class_1309 living) {
                        targetHp = living.method_6032();
                        targetMaxHp = living.method_6063();
                    }
                }
                Bridge.sampleV2("1.21.10", player.method_23317(), player.method_23318(), player.method_23321(),
                    player.method_6032(),player.method_6063(),player.method_7344().method_7586(),
                    world.method_27983().method_29177().toString(),world.method_8532(),
                    stack.method_7960() ? "" : stack.method_7964().getString(),stack.method_7947(),
                    biome, targetKind, targetName, targetHp, targetMaxHp,
                    player.field_7520, weather,
                    offhand.method_7960() ? "" : offhand.method_7964().getString(),
                    player.method_6096());
            } catch (RuntimeException | LinkageError e) { Bridge.fail(e); }
        });
    }
}
