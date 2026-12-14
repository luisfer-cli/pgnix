# pgnix

Explorador de bases de partidas PGN para terminal, usable como TUI y CLI.

```bash
cargo run -- partidas.pgn
cargo run -- search partidas.pgn 'white:Carlsen date:2020..2024 elo:2600+'
cargo run -- show partidas.pgn 12
cargo run -- validate partidas.pgn
cargo run -- find-position partidas.pgn --game 12 --ply 24
cargo run -- openings partidas.pgn --game 12 --ply 24
cargo run -- analyze partida.pgn --engine stockfish --depth 18 --output analizada.pgn
```

## CLI

Los comandos aceptan `-` como archivo de entrada para leer PGN desde `stdin`; las salidas `--output -` escriben en `stdout`. Los archivos de salida se crean sin sobrescribir uno existente.

```bash
# Listar o buscar; los términos se combinan con AND
pgnix list partidas.pgn
pgnix search partidas.pgn 'white:Carlsen black:Anand date:2020..2024 result:1-0'
pgnix search partidas.pgn 'eco:C42 elo:2600+' --format json
pgnix list partidas.pgn white:Ada --format csv

# Posiciones: FEN o partida y ply (ply 0 es la posición inicial)
pgnix find-position partidas.pgn --game 12 --ply 24
pgnix find-position partidas.pgn --fen 'rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2'
pgnix openings partidas.pgn --game 12 --ply 24
pgnix inspect partidas.pgn 12 24

# Análisis de todas las partidas del archivo; progreso por stderr
pgnix analyze partidas.pgn --engine stockfish --depth 18 --threads 2 --hash 256 --output analizadas.pgn
cat partidas.pgn | pgnix analyze - --engine stockfish --depth 16 --output - > analizadas.pgn

# Validación, estadísticas, exportación filtrada y deduplicación
pgnix validate partidas.pgn
pgnix convert partidas.pgn --to json --output partidas.json
pgnix convert partidas.pgn --to csv --output partidas.csv
pgnix stats partidas.pgn --by player
pgnix stats partidas.pgn --by opening
pgnix stats partidas.pgn --by year
pgnix export partidas.pgn 'event:Candidates date:2020..2024' --output seleccionadas.pgn
pgnix dedupe partidas.pgn --dry-run
pgnix dedupe partidas.pgn --output sin-duplicados.pgn
```

`--format` admite `text`, `csv` y `json` para `list`/`search`. `convert --to` transforma el archivo entero a PGN, CSV o JSON (incluye los metadatos y el PGN serializado). `analyze` añade evaluaciones `[%eval ...]` a la línea principal; usa un motor UCI ya instalado. `dedupe` conserva la primera partida con los mismos jugadores, fecha, evento, ronda y secuencia de jugadas principal; `--dry-run` informa duplicados sin escribir archivos.

## TUI

- Al abrir un PGN se muestra el listado; `↑/↓` o `j/k` eligen una partida y `Enter` la abre.
- En la lista: `a` añade una partida, `e` edita sus cabeceras PGN en un popup, `d` solicita confirmación para eliminar, `o` alterna entre orden PGN, jugadores, fecha y resultado, `Espacio` marca partidas para exportación (se resaltan con fondo y ◆), `[`/`]` desplazan la información PGN y `PageUp`/`PageDown` avanzan rápidamente. `?` muestra la ayuda de atajos.
- En el popup, `Tab`/`↑`/`↓` cambian de campo, `Enter` confirma y `Esc` cancela.
- `u` deshace y `U` rehace cambios; `s` guarda. `:export ruta.pgn` exporta las partidas marcadas (o la seleccionada si no hay marcas) a un archivo nuevo, sin sobrescribir uno existente. `n`/`N` salta entre posiciones comentadas o anotadas.
- En la lista, `A` analiza la línea principal completa con el motor UCI configurado. Muestra el progreso, `Esc` cancela y, al terminar, añade las evaluaciones como comentarios `[%eval ...]` al PGN; guarda después con `:w`.
- `M` abre el formulario de configuración del motor: ejecutable UCI, profundidad, hilos, memoria Hash y variantes. Las preferencias quedan guardadas; también se puede abrir desde `:motor configurar`. Esto configura motores UCI ya instalados (por ruta o nombre disponible en `PATH`), no descarga binarios.
- `p` desde una posición busca en la base las partidas que la alcanzan; los filtros de cabeceras activos se combinan con esa búsqueda. `:posicion borrar` quita el filtro de posición.
- `b` abre el explorador de aperturas para la posición actual: frecuencia de cada continuación y porcentajes de victorias blancas, tablas y victorias negras. `↑/↓` elige y `Enter` juega la continuación seleccionada.
- Después de `A` analizar la partida, `x` recorre imprecisiones, errores y errores graves según la caída de evaluación (umbrales orientativos de 0,5/1/2 peones).
- En la partida se muestran el tablero y el árbol de jugadas, incluidas las variantes; `Esc` vuelve al listado sin descartar cambios.
- `←/→` o `h/l`: recorrer jugadas
- `[` / `]`: cambiar entre la jugada actual y sus variantes alternativas
- `g` / `G`: posición inicial/final
- `r`: girar el tablero y sus coordenadas
- `q`: salir
- `i`: entrar en modo `INSERT` en el tablero. Escribe una jugada en notación algebraica SAN (por ejemplo `e4`, `Nf3` u `O-O`) y pulsa `Enter`: se añade a la posición actual como continuación o variante, sin reemplazar las existentes. Si ya existe, se selecciona.
- `c`: añadir un comentario a la posición; `C`: editar el último comentario (se abre con su texto actual y permite mover el cursor con flechas, `Home`/`End`, borrar e insertar). Dentro de `INSERT`, `/borrar-comentario` lo elimina. En `INSERT`, `/nag !`, `/nag ?`, `/nag !!`, `/nag ??`, `/nag !?` y `/nag ?!` añaden símbolos estándar a la jugada seleccionada. Las directivas `[%cal]` y `[%csl]` actualizan las marcas gráficas del tablero. `PageUp`/`PageDown` desplazan comentarios largos.
- En `INSERT`, con el campo vacío, `←/→` recorren jugadas y `↑/↓` cambian de variante. `/editar SAN` cambia la jugada seleccionada si no tiene continuaciones; `/borrar!` elimina la jugada seleccionada **y todas sus continuaciones**. Ambos comandos se confirman con `Enter`.
- En `INSERT`, `/comentario texto` añade un comentario y `/cabecera Nombre=Valor` cambia una cabecera. `Esc` vuelve a `NORMAL`; después utiliza `:w` para guardar.
- `/`: buscar partidas por cabeceras; los términos se combinan con AND, por ejemplo `white:Carlsen black:Anand date:2020..2024 elo:2600+ result:1-0`. Admite también `event`, `eco`, `opening`, `whiteelo` y `blackelo`; `Enter` aplica y `Esc` cancela. `p` desde una posición filtra por las partidas que llegaron a ella; `:posicion borrar` quita ese filtro.
- `b` abre el explorador de aperturas para la posición actual; muestra frecuencia y porcentajes por resultado. `↑/↓` selecciona una continuación y `Enter` la añade/selecciona.
- Tras analizar una partida con `A`, `x` salta por las imprecisiones, errores y errores graves detectados con umbrales orientativos de pérdida de evaluación de 0,5/1/2 peones.
- `:w`: guardar el borrador; `:wq`: guardar y salir.
- `:q`: salir si no hay cambios; `:q!`: descartar el borrador y salir.

Las operaciones de `INSERT` modifican el árbol de la partida en memoria y regeneran el PGN seleccionado; cada jugada nueva se valida contra la posición actual. El guardado sigue siendo atómico y rechaza cambios externos o enlaces simbólicos.

## Colores

Opcionalmente, crea `~/.config/pgnix/colors.conf`. Si `XDG_CONFIG_HOME` está definido, se utiliza `$XDG_CONFIG_HOME/pgnix/colors.conf`. Por compatibilidad, si no existe el archivo nuevo, se lee la configuración anterior en `chessdb/colors.conf` dentro del mismo directorio de configuración. Los cambios se aplican al iniciar la TUI; las claves omitidas conservan su valor predeterminado. Cada valor es un índice ANSI de `0` a `255`, un color RGB hexadecimal como `#81a1c1` (requiere soporte truecolor), `default` o `transparent`; ambos últimos usan el color predeterminado de la terminal. Los índices de `0` a `15` dependen de la paleta de tu terminal.

```ini
# Interfaz
foreground = default
background = default
border = default
title = default
status = default
selection_foreground = default
selection_background = default

# Tablero y piezas (valores predeterminados)
light_square = 6
dark_square = 4
white_piece = 15
black_piece = 0

# Flechas y casillas marcadas en el PGN
annotation_green = 2
annotation_red = 1
annotation_yellow = 3
annotation_blue = 4
```

Con ambos colores de selección en `default`, se invierten los colores como en la configuración original. Si el archivo contiene una opción desconocida o un valor inválido, se indica el error al iniciar. Elige colores que contrasten tanto para las piezas blancas como para las negras sobre ambos tipos de casilla.

Hay un tema listo para terminales con paleta Nord en `themes/nord.conf`. Copia su contenido a tu archivo de configuración para activarlo.

El tablero ocupa 40 columnas por 24 filas, con casillas de cinco columnas por tres filas y piezas centradas en ambos ejes. Su proporción visual es aproximadamente cuadrada y depende de la fuente de la terminal. Las piezas usan letras ASCII: `K Q R B N P` para blancas y `k q r b n p` para negras; sus colores predeterminados son ANSI 15 y ANSI 0, respectivamente. Para terminales con paleta Nord, las casillas usan ANSI 6 (Cyan/Frost) para las claras y ANSI 4 (Frost azul) para las oscuras; los tonos exactos los determina la paleta configurada en la terminal. No requiere fuentes especiales ni gráficos de terminal. El tablero y el árbol se reorganizan en terminales estrechas. Para mostrar el tablero completo se necesita un área interior de 40 × 24, además de los bordes y el resto de la interfaz.

También se renderizan anotaciones de tablero estándar en comentarios PGN: flechas `[%cal Ge2e4]` y casillas marcadas con esquinas `[%csl Ra1,Yb2]`. Los códigos `G`, `R`, `Y` y `B` usan los colores verde, rojo, amarillo y azul de la paleta ANSI de la terminal. Se muestran en la posición asociada al comentario.

Las directivas visuales `[%cal]` y `[%csl]` se muestran en el tablero y no se duplican como texto en el panel de comentarios. Los datos `[%eval]`, `[%clk]` y `[%emt]` se conservan y se muestran junto con el comentario.

### Motor UCI

Chessdb puede analizar la posición seleccionada con un motor UCI instalado por separado. En modo normal, dentro de la TUI:

- `:motor ruta /ruta/al/ejecutable`: configurar el ejecutable (también se acepta un nombre disponible en `PATH`).
- `:motor profundidad 18`: ajustar la profundidad entre 1 y 64.
- `:motor on` y `:motor off`: activar y desactivar el análisis.
- `:motor hilos 1`, `:motor memoria 64` y `:motor variantes 3`: limitar recursos y fijar el número de líneas candidatas.
- `1`–`8`: elegir una línea candidata del motor. `v`: recorrer esa variante sin mover la partida; `Enter` añade la línea analizada al árbol y `Esc` sale de la vista previa.

La evaluación y la profundidad aparecen en el panel del motor, desde la perspectiva de las blancas; `#` indica mate. Al cambiar de posición se inicia un análisis nuevo. La ruta, la profundidad, los límites de recursos y el estado de activación se guardan automáticamente; por defecto el motor arranca desactivado. El análisis no se guarda en el PGN. El motor no se incluye con pgnix y solo deben ejecutarse programas de confianza.

### Configuración persistente

Las preferencias se guardan en `~/.config/pgnix/config.conf`, o en `$XDG_CONFIG_HOME/pgnix/config.conf` si `XDG_CONFIG_HOME` es una ruta absoluta. El directorio y el archivo se crean al guardar la primera preferencia. También se pueden editar a mano:

```ini
# Ejecutable UCI; se aceptan nombres en PATH y rutas con espacios
engine_path=stockfish
engine_depth=18
engine_enabled=false
engine_threads=1
engine_hash_mb=64
engine_multipv=3
```

`engine_enabled` acepta `true` o `false`; si está activo, el motor se inicia automáticamente al abrir una partida. La profundidad debe estar entre 1 y 64; los hilos, entre 1 y 64; la memoria Hash, entre 16 y 4096 MB; y las líneas candidatas entre 1 y 8. Para un equipo modesto, `engine_threads=1` y `engine_hash_mb=64` reducen el uso de recursos. El motor muestra las mejores variantes en el panel horizontal. Si el archivo no existe se usan los valores predeterminados; si contiene una opción conocida inválida, se muestra el error al iniciar. Los comentarios y opciones desconocidas se conservan al guardar. Los colores siguen en `colors.conf`, separado de estas preferencias.

Se leen las líneas principales, posiciones iniciales FEN y archivos PGN con varias partidas.

## Organización del código

- `src/main.rs`: estado de la aplicación, interacción y composición de la TUI.
- `src/cli.rs`: argumentos y comandos de la línea de comandos.
- `src/config.rs`: lectura y guardado de preferencias.
- `src/game.rs`: lectura y escritura de PGN, árbol de jugadas y datos asociados.
- `src/board.rs`: representación del tablero y sus anotaciones.
- `src/theme.rs`: configuración de colores.
- `src/tests.rs`: pruebas del comportamiento de la aplicación.
