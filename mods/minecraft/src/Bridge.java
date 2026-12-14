package gamemate;

import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.concurrent.*;
import com.google.gson.JsonObject;

/** No world, network, key, or inventory writes. Only immutable samples leave the tick. */
final class Bridge {
    private static final ThreadPoolExecutor writer = new ThreadPoolExecutor(
        0, 1, 12, TimeUnit.SECONDS, new ArrayBlockingQueue<Runnable>(1),
        task -> { Thread t = new Thread(task,"GameMate-local"); t.setDaemon(true);
            t.setPriority(Thread.MIN_PRIORITY); return t; }, new ThreadPoolExecutor.DiscardOldestPolicy());
    private static int tick;
    private static boolean active;
    private static boolean disabled;
    private static String pid;
    static boolean due(boolean offline) {
        if (disabled) return false;
        if (!offline) {
            if (active) writer.execute(() -> publish(null));
            tick=0;
            active=false;
            return false;
        }
        if (tick++ % 20 != 0) return false;
        active=true;
        return true;
    }

    private static String clampStr(String s, int maxChars) {
        if (s == null || s.isEmpty()) return "";
        String cleaned = s.replaceAll("[\\p{Cntrl}]", "");
        return cleaned.length() <= maxChars ? cleaned : cleaned.substring(0, maxChars);
    }

    static void sample(String version, double x, double y, double z, float hp, float max,
                       int food, String dimension, long time, String item, int count) {
        sampleV2(version, x, y, z, hp, max, food, dimension, time, item, count,
            "", "", "", null, null, null, "", "", null);
    }

    static void sampleV2(String version, double x, double y, double z, float hp, float max,
                         int food, String dimension, long time, String item, int count,
                         String biome, String targetKind, String targetName,
                         Float targetHp, Float targetMaxHp, Integer xpLevel,
                         String weather, String offhand, Integer armor) {
        final long at = System.currentTimeMillis();
        final String safeItem = clampStr(item, 48);
        final String safeBiome = clampStr(biome, 128);
        final String safeKind = ("block".equals(targetKind) || "entity".equals(targetKind)) ? targetKind : "";
        final String safeTarget = clampStr(targetName, 64);
        final String safeWeather = ("clear".equals(weather) || "rain".equals(weather) || "thunder".equals(weather)) ? weather : "";
        final String safeOffhand = clampStr(offhand, 48);
        writer.execute(() -> {
            JsonObject o = new JsonObject();
            o.addProperty("version", version);
            o.addProperty("at", at);
            o.addProperty("x", (int)Math.floor(x));
            o.addProperty("y", (int)Math.floor(y));
            o.addProperty("z", (int)Math.floor(z));
            o.addProperty("hp", hp);
            o.addProperty("max", max);
            o.addProperty("food", food);
            o.addProperty("dimension", clampStr(dimension, 128));
            o.addProperty("time", Math.floorMod(time, 24000L));
            o.addProperty("item", safeItem);
            o.addProperty("count", count);
            if (!safeBiome.isEmpty()) o.addProperty("biome", safeBiome);
            if (!safeKind.isEmpty()) o.addProperty("target_kind", safeKind);
            if (!safeTarget.isEmpty()) o.addProperty("target_name", safeTarget);
            if (targetHp != null) o.addProperty("target_hp", targetHp);
            if (targetMaxHp != null) o.addProperty("target_max_hp", targetMaxHp);
            if (xpLevel != null) o.addProperty("xp_level", xpLevel);
            if (!safeWeather.isEmpty()) o.addProperty("weather", safeWeather);
            if (!safeOffhand.isEmpty()) o.addProperty("offhand", safeOffhand);
            if (armor != null) o.addProperty("armor", armor);
            publish(o);
        });
    }

    static void fail(Throwable e) {
        due(false);
        disabled=true;
        System.err.println("GameMate local bridge disabled: "+e.getClass().getSimpleName());
    }

    private static void publish(JsonObject o) {
        try {
            if (pid == null) pid = ManagementFactory.getRuntimeMXBean().getName().split("@")[0];
            if (!pid.matches("[0-9]{1,10}")) return;
            Path folder = Paths.get(System.getenv("LOCALAPPDATA"), "GameJarvis", "minecraft-v1");
            Path file = folder.resolve(pid+".json");
            if (o==null) { Files.deleteIfExists(file); return; }
            o.addProperty("pid", Integer.parseInt(pid));
            Files.createDirectories(folder);
            Path tmp = Files.createTempFile(folder, pid+"-", ".tmp");
            try {
                Files.write(tmp,o.toString().getBytes(StandardCharsets.UTF_8));
                Files.move(tmp,file, StandardCopyOption.ATOMIC_MOVE,StandardCopyOption.REPLACE_EXISTING);
            } finally { Files.deleteIfExists(tmp); }
        } catch (IOException | RuntimeException ignored) {
            // Do not interrupt gameplay. Desktop ignores stale snapshots.
        }
    }
}
