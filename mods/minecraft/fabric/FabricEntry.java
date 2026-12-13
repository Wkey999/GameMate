package gamemate;

import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;

public final class FabricEntry implements ClientModInitializer {
    @Override public void onInitializeClient() {
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            try {
                var server=client.method_1576();
                var player=client.field_1724;
                if (!Bridge.due(player!=null && server!=null && !server.method_3860())) return;
                var world=player.method_73183();
                var stack=player.method_6047();
                Bridge.sample("1.21.10", player.method_23317(), player.method_23318(), player.method_23321(),
                    player.method_6032(),player.method_6063(),player.method_7344().method_7586(),
                    world.method_27983().method_29177().toString(),world.method_8532(),
                    stack.method_7960() ? "" : stack.method_7964().getString(),stack.method_7947());
            } catch (RuntimeException | LinkageError e) { Bridge.fail(e); }
        });
    }
}
