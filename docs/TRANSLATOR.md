# Plugin translator design

The translator (D16) is built last, but it is designed while the plugin API grows. This file is where that design accumulates.

## Sources

| Platform | Language | API namespace | Manifest |
|---|---|---|---|
| Altay (PocketMine-MP 5 fork) | PHP 8.1 | `pocketmine\` | `plugin.yml`: `name`, `version`, `main`, `api`, `depend`, `softdepend`, `loadbefore`, `load`, `commands`, `permissions` |
| PowerNukkitX | Java 21 | `cn.nukkit` | `plugin.yml`: `name`, `version`, `main`, `api`, `depend`, `softdepend`, `loadbefore`, `load` |

## Approach

1. Parse the plugin source and its manifest.
2. Map every API call it makes onto the Lesslands plugin API using the table below.
3. Emit a Lesslands plugin, or a report listing each construct that has no mapping.

PowerNukkitX first: Java is statically typed, so call targets are known. PHP needs type inference from PHPStan annotations and will translate a smaller share of plugins.

## Never translatable

Reflection and class loading, threads (`AsyncTask`, `ExecutorService`), raw file and network access outside host functions, native extensions (`ext-*`, JNI), Composer or Maven dependencies that are themselves not translatable.

## API mapping

One row per Lesslands plugin API item, added when the item is added.

| Lesslands API | Altay | PowerNukkitX | Notes |
|---|---|---|---|
