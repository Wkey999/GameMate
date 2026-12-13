package gamemate;

import net.minecraft.client.Minecraft;
import net.minecraftforge.api.distmarker.Dist;
import net.minecraftforge.event.TickEvent;
import net.minecraftforge.eventbus.api.SubscribeEvent;
import net.minecraftforge.fml.common.Mod;

@Mod("gamemate_local")
public final class ForgeEntry {
    @Mod.EventBusSubscriber(modid="gamemate_local", value=Dist.CLIENT)
    public static final class Client {
        @SubscribeEvent public static void tick(TickEvent.ClientTickEvent event) {
            if (event.phase != TickEvent.Phase.END) return;
            try {
                var client=Minecraft.m_91087_();
                var server=client.m_91092_();
                var player=client.f_91074_;
                if (!Bridge.due(player!=null && server!=null && !server.m_6992_())) return;
                var world=player.m_9236_();
                var stack=player.m_21205_();
                Bridge.sample("1.20.1",player.m_20185_(),player.m_20186_(),player.m_20189_(),
                    player.m_21223_(),player.m_21233_(),player.m_36324_().m_38702_(),
                    world.m_46472_().m_135782_().toString(),world.m_46468_(),
                    stack.m_41619_() ? "" : stack.m_41786_().getString(),stack.m_41613_());
            } catch (RuntimeException | LinkageError e) { Bridge.fail(e); }
        }
    }
}
