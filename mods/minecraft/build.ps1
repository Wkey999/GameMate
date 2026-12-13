param([Parameter(Mandatory)][string]$MinecraftRoot,
    [Parameter(Mandatory)][string]$Jdk21, [string]$FabricInstance='11.28')
$ErrorActionPreference='Stop'
$lib=Join-Path $MinecraftRoot 'libraries'
$dest=Join-Path $PSScriptRoot '..\..\target\minecraft'
$instance=Join-Path $MinecraftRoot "versions\$FabricInstance"
foreach($profile in 'forge-1.15.2','forge-1.20.1','fabric'){
    $src=Join-Path $PSScriptRoot $profile
    $out=Join-Path $dest $profile
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $deps=@("$lib\com\google\code\gson\gson\2.10.1\*.jar","$lib\com\mojang\brigadier\1.3.10\*.jar","$lib\com\mojang\datafixerupper\9.0.19\*.jar")
    if($profile -eq 'fabric'){
        $level='21'
        $entry='FabricEntry'
        $deps+=@("$lib\net\fabricmc\fabric-loader\0.19.3\*.jar","$instance\.fabric\remappedJars\minecraft-1.21.10-*\client-intermediary.jar","$instance\.fabric\processedMods\fabric-api-base-*.jar","$instance\.fabric\processedMods\fabric-lifecycle-events-*.jar")
        Copy-Item -LiteralPath "$src\fabric.mod.json" -Destination $out
        $name='fabric-1.21.10'
    } else {
        $name=$profile
        $entry='ForgeEntry'
        if ($profile -eq 'forge-1.15.2') {
            $level='8'
            $deps+="$lib\net\minecraftforge\mergetool\*\*-api.jar"
            $ver='1.15.2-31.2.57'
            $deps+=@("$lib\net\minecraft\client\1.15*\*-srg.jar","$lib\net\minecraftforge\eventbus\2.*\*.jar")
        } else {
            $level='17'
            $ver='1.20.1-47.4.13'
            $deps+=@("$lib\net\minecraft\client\1.20.1-*\*-srg.jar","$lib\net\minecraftforge\eventbus\6.*\*.jar","$lib\net\minecraftforge\javafmllanguage\$ver\*.jar","$lib\net\minecraftforge\fmlcore\$ver\*.jar","$lib\net\minecraftforge\fmlloader\$ver\*.jar","$lib\net\minecraftforge\mergetool\*\*-api.jar")
        }
        $deps+=@("$lib\net\minecraftforge\forge\$ver\*-client.jar","$lib\net\minecraftforge\forge\$ver\*-universal.jar")
        New-Item -ItemType Directory -Force -Path "$out\META-INF" | Out-Null
        Copy-Item -LiteralPath "$src\mods.toml" -Destination "$out\META-INF"
    }
    $cp=(Get-ChildItem -Path $deps -File -ErrorAction SilentlyContinue).FullName -join ';'
    & "$Jdk21\bin\javac.exe" '-J-Duser.language=en' --release $level -Xlint:-options -proc:none -encoding UTF-8 -classpath $cp -d $out "$PSScriptRoot\src\Bridge.java" "$src\$entry.java"
    if ($LASTEXITCODE -ne 0){throw "Cannot compile $name"}
    & "$Jdk21\bin\jar.exe" cf "$dest\gamemate-local-$name-2.1.1.jar" -C $out .
    if ($LASTEXITCODE -ne 0){throw "Cannot package $name"}
    Write-Output "Built $name"
}
