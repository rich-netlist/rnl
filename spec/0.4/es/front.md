<!-- translated from en/front.md sha256:fd1dbc27209a -->

# Estándar del lenguaje RNL, versión 0.4

RNL (Rich Netlist) se escribe en los comentarios de un netlist de circuito. Describe cómo se dibuja el circuito como un esquema y qué significan sus partes, mientras que el netlist por sí solo define el circuito. Este documento es el estándar de la versión 0.4 del lenguaje.

- El texto en inglés es normativo. Sus traducciones, nombradas `rnl-0.4.<lang>.md` según una etiqueta de idioma como `zh` o `ja`, son informativas; cuando una traducción difiera, prevalece el texto en inglés.
- La lista de palabras `rnl-words-0.4.json` y su esquema `rnl-words-0.4.schema.json` forman parte de este estándar (5.3, Anexo A).
- Los principios de RNL se encuentran en `rich-netlist.md` (en inglés, texto autorizado; traducciones: `rich-netlist.<lang>.md`); este estándar se refiere a ellos como "Principios".
- Las versiones 0.x no prometen compatibilidad entre sí (16.1).
- Este texto revisa la versión 0.3 conforme al borrador de la versión 0.4 del 2026-11-19; el Anexo D enumera los cambios.

**Cambios en esta revisión de 0.4**, cada uno de los cuales puede cambiar la lectura de un archivo escrito antes:

1. Los registros de nivel superior de un archivo incluido son registros del nivel que lo incluye (6.1). Sus reglas actúan allí, sus nombres `$` y `%` son los de ese nivel, y el lugar de la línea de inclusión los ordena (2.6).
2. Un nombre que un archivo posterior vuelve a vincular prevalece, con una indicación (6.6).
3. De los registros del solucionador de varios archivos de una cadena de inclusión, surten efecto los del archivo más alto (17).
4. Registros de comentario, `type="comment"` (2.10).
5. `circuit` en los registros del solucionador: un registro cuyo circuito ha cambiado no surte efecto (17).
6. En un registro del solucionador, un nombre no encontrado es una advertencia, no un error (7.6, 17).
7. La comprobación `numbering` de 5.9 se calcula con FNV-1a en lugar de SHA-256. En un archivo escrito antes, las sentencias numeradas quedan desactivadas hasta que sus niveles vuelvan a resolverse.
8. `hash` es solo una indicación de una herramienta; el estándar ya no describe qué abarca (17).
9. El estándar ya no nombra sufijos de archivo; el lenguaje en que comienza un archivo, y si es un archivo de paquete, son entradas para la herramienta (2.2, 2.7).
10. Un valor de cadena largo se escribe en trozos: dentro de paréntesis y corchetes, las cadenas escritas como valor y separadas solo por espacios en blanco y comentarios son una sola cadena (3.7). Un encabezado de registro también puede contenerla: el único cambio de la forma externa (16.1).
11. El registro de encabezado de un archivo incluido completa el nivel que lo incluye: un paquete de un nombre del que ese nivel no tiene ninguno cuenta como escrito en su registro de encabezado, y sus reglas actúan también allí; de varios archivos incluidos que escriben un mismo nombre, el primero en el orden de lectura (16.3).
