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
                Minecraft client=Minecraft.func_71410_x();
                net.minecraft.server.integrated.IntegratedServer server=client.func_71401_C();
                net.minecraft.client.entity.player.ClientPlayerEntity player=client.field_71439_g;
                if (!Bridge.due(player!=null && server!=null && !server.func_71344_c())) return;
                net.minecraft.item.ItemStack stack=player.func_184614_ca();
                Bridge.sample("1.15.2",player.func_226277_ct_(),player.func_226278_cu_(),player.func_226281_cx_(),
                    player.func_110143_aJ(),player.func_110138_aP(),player.func_71024_bL().func_75116_a(),
                    String.valueOf(net.minecraft.world.dimension.DimensionType.func_212678_a(player.field_71093_bK)),
                    player.field_70170_p.func_72820_D(),stack.func_190926_b() ? "" : stack.func_200301_q().getString(),
                    stack.func_190916_E());
            } catch (RuntimeException | LinkageError e) { Bridge.fail(e); }
        }
    }
}
