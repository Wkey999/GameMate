package gamemate;

import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
import net.neoforged.api.distmarker.Dist;
import net.neoforged.bus.api.SubscribeEvent;
import net.neoforged.fml.common.EventBusSubscriber;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.client.event.ClientTickEvent;

@Mod("gamemate_local")
public final class NeoForgeEntry {
    @EventBusSubscriber(modid = "gamemate_local", value = Dist.CLIENT)
    public static final class Client {
        @SubscribeEvent
        public static void tick(ClientTickEvent.Post event) {
            try {
                var client = Minecraft.getInstance();
                var server = client.getSingleplayerServer();
                var player = client.player;
                if (!Bridge.due(player != null && server != null && !server.isPublished())) return;
                var world = player.level();
                var stack = player.getMainHandItem();
                var offhand = player.getOffhandItem();
                String biome = world.getBiome(player.blockPosition()).unwrapKey()
                    .map(k -> k.location().toString()).orElse("");
                String weather = world.isThundering() ? "thunder" : (world.isRaining() ? "rain" : "clear");
                String targetKind = "";
                String targetName = "";
                Float targetHp = null;
                Float targetMaxHp = null;
                HitResult hit = client.hitResult;
                if (hit instanceof BlockHitResult bhr && hit.getType() == HitResult.Type.BLOCK) {
                    targetKind = "block";
                    targetName = world.getBlockState(bhr.getBlockPos()).getBlock().getName().getString();
                } else if (hit instanceof EntityHitResult ehr) {
                    targetKind = "entity";
                    var entity = ehr.getEntity();
                    targetName = entity.getDisplayName().getString();
                    if (entity instanceof LivingEntity living) {
                        targetHp = living.getHealth();
                        targetMaxHp = living.getMaxHealth();
                    }
                }
                Bridge.sampleV2(
                    "1.21.1",
                    player.getX(), player.getY(), player.getZ(),
                    player.getHealth(), player.getMaxHealth(),
                    player.getFoodData().getFoodLevel(),
                    world.dimension().location().toString(),
                    world.getDayTime(),
                    stack.isEmpty() ? "" : stack.getHoverName().getString(),
                    stack.getCount(),
                    biome, targetKind, targetName, targetHp, targetMaxHp,
                    player.experienceLevel, weather,
                    offhand.isEmpty() ? "" : offhand.getHoverName().getString(),
                    player.getArmorValue()
                );
            } catch (RuntimeException | LinkageError e) { Bridge.fail(e); }
        }
    }
}
