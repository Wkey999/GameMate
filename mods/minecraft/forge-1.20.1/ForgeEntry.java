package gamemate;

import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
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
                var offhand=player.m_21206_();
                String biome = world.m_204166_(player.m_20183_()).m_203543_()
                    .map(k -> k.m_135782_().toString()).orElse("");
                String weather = world.m_46469_() ? "thunder" : (world.m_46471_() ? "rain" : "clear");
                String targetKind = "";
                String targetName = "";
                Float targetHp = null;
                Float targetMaxHp = null;
                HitResult hit = client.f_91077_;
                if (hit instanceof BlockHitResult bhr && hit.m_6662_() == HitResult.Type.BLOCK) {
                    targetKind = "block";
                    targetName = world.m_8055_(bhr.m_82425_()).m_60734_().m_49954_().getString();
                } else if (hit instanceof EntityHitResult ehr) {
                    targetKind = "entity";
                    var entity = ehr.m_82443_();
                    targetName = entity.m_5446_().getString();
                    if (entity instanceof LivingEntity living) {
                        targetHp = living.m_21223_();
                        targetMaxHp = living.m_21233_();
                    }
                }
                Bridge.sampleV2("1.20.1",player.m_20185_(),player.m_20186_(),player.m_20189_(),
                    player.m_21223_(),player.m_21233_(),player.m_36324_().m_38702_(),
                    world.m_46472_().m_135782_().toString(),world.m_46468_(),
                    stack.m_41619_() ? "" : stack.m_41786_().getString(),stack.m_41613_(),
                    biome, targetKind, targetName, targetHp, targetMaxHp,
                    player.f_36078_, weather,
                    offhand.m_41619_() ? "" : offhand.m_41786_().getString(),
                    player.m_21230_());
            } catch (RuntimeException | LinkageError e) { Bridge.fail(e); }
        }
    }
}
