# pgnix

Explorador de bases de partidas PGN para terminal, usable como TUI y CLI.

```bash
cargo run -- partidas.pgn                 # TUI
cargo run -- list partidas.pgn            # índice
cargo run -- list partidas.pgn carlsen    # búsqueda en cabeceras
cargo run -- show partidas.pgn 12         # partida y jugadas
```

## TUI

- Al abrir un PGN se muestra el listado; `↑/↓` o `j/k` eligen una partida y `Enter` la abre.
- En la partida se muestran el tablero y el árbol de jugadas, incluidas las variantes; `Esc` vuelve al listado sin descartar cambios.
- `←/→` o `h/l`: recorrer jugadas
- `[` / `]`: cambiar entre la jugada actual y sus variantes alternativas
- `g` / `G`: posición inicial/final
- `r`: girar el tablero y sus coordenadas
- `q`: salir
- `i`: entrar en modo `INSERT` en el tablero. Escribe una jugada en notación algebraica SAN (por ejemplo `e4`, `Nf3` u `O-O`) y pulsa `Enter`: se añade a la posición actual como continuación o variante, sin reemplazar las existentes. Si ya existe, se selecciona.
- En `INSERT`, con el campo vacío, `←/→` recorren jugadas y `↑/↓` cambian de variante. `/editar SAN` cambia la jugada seleccionada si no tiene continuaciones; `/borrar!` elimina la jugada seleccionada **y todas sus continuaciones**. Ambos comandos se confirman con `Enter`.
- En `INSERT`, `/comentario texto` añade un comentario y `/cabecera Nombre=Valor` cambia una cabecera. `Esc` vuelve a `NORMAL`; después utiliza `:w` para guardar.
- `/`: buscar partidas por cualquier cabecera (jugador, torneo/evento, fecha, resultado, etc.); `Enter` aplica el filtro y `Esc` cancela.
- `:w`: guardar el borrador; `:wq`: guardar y salir.
- `:q`: salir si no hay cambios; `:q!`: descartar el borrador y salir.

Las operaciones de `INSERT` modifican el árbol de la partida en memoria y regeneran el PGN seleccionado; cada jugada nueva se valida contra la posición actual. El guardado sigue siendo atómico y rechaza cambios externos o enlaces simbólicos.

## Colores

Opcionalmente, crea `~/.config/pgnix/colors.conf`. Si `XDG_CONFIG_HOME` está definido, se utiliza `$XDG_CONFIG_HOME/pgnix/colors.conf`. Por compatibilidad, si no existe el archivo nuevo, se lee la configuración anterior en `chessdb/colors.conf` dentro del mismo directorio de configuración. Los cambios se aplican al iniciar la TUI; las claves omitidas conservan su valor predeterminado. Cada valor es un índice ANSI de `0` a `255`, un color RGB hexadecimal como `#81a1c1` (requiere soporte truecolor) o `default` para usar el color predeterminado de la terminal. Los índices de `0` a `15` dependen de la paleta de tu terminal.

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

Las directivas visuales `[%cal]` y `[%csl]` no se repiten como texto en el panel de comentarios; el resto del contenido de esos comentarios sí se conserva.

En la posición seleccionada se muestran también los datos de comentarios `[%eval 0.35]` o `[%eval #3]` (evaluación del motor), `[%clk 0:04:59]` (tiempo restante en el reloj tras la jugada) y `[%emt 0:00:03]` (tiempo empleado). Se conservan los valores originales, incluida una posible profundidad como `[%eval 0.35,20]`, y se muestran igualmente en variantes. Son datos del PGN: la aplicación no calcula evaluaciones ni tiempos.

### Motor UCI

Chessdb puede analizar la posición seleccionada con un motor UCI instalado por separado. En modo normal, dentro de la TUI:

- `:motor ruta /ruta/al/ejecutable`: configurar el ejecutable (también se acepta un nombre disponible en `PATH`).
- `:motor profundidad 18`: ajustar la profundidad entre 1 y 64.
- `:motor on` y `:motor off`: activar y desactivar el análisis.

La evaluación y la profundidad aparecen sobre el árbol, desde la perspectiva de las blancas; `#` indica mate. Al cambiar de posición se inicia un análisis nuevo. La ruta, la profundidad y el estado de activación se guardan automáticamente; por defecto el motor arranca desactivado. El análisis no se guarda en el PGN. El motor no se incluye con pgnix y solo deben ejecutarse programas de confianza.

### Configuración persistente

Las preferencias se guardan en `~/.config/pgnix/config.conf`, o en `$XDG_CONFIG_HOME/pgnix/config.conf` si `XDG_CONFIG_HOME` es una ruta absoluta. El directorio y el archivo se crean al guardar la primera preferencia. También se pueden editar a mano:

```ini
# Ejecutable UCI; se aceptan nombres en PATH y rutas con espacios
engine_path=stockfish
engine_depth=18
engine_enabled=false
```

`engine_enabled` acepta `true` o `false`; si está activo, el motor se inicia automáticamente al abrir una partida. La profundidad debe estar entre 1 y 64. Si el archivo no existe se usan los valores predeterminados; si contiene una opción conocida inválida, se muestra el error al iniciar. Los comentarios y opciones desconocidas se conservan al guardar. Los colores siguen en `colors.conf`, separado de estas preferencias.

Se leen las líneas principales, posiciones iniciales FEN y archivos PGN con varias partidas.

## Organización del código

- `src/main.rs`: estado de la aplicación, interacción y composición de la TUI.
- `src/cli.rs`: argumentos y comandos de la línea de comandos.
- `src/config.rs`: lectura y guardado de preferencias.
- `src/game.rs`: lectura y escritura de PGN, árbol de jugadas y datos asociados.
- `src/board.rs`: representación del tablero y sus anotaciones.
- `src/theme.rs`: configuración de colores.
- `src/tests.rs`: pruebas del comportamiento de la aplicación.
