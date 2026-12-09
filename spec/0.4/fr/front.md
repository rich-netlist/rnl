<!-- translated from en/front.md sha256:fd1dbc27209a -->
# Norme du langage RNL, version 0.4

RNL (Rich Netlist) s’écrit dans les commentaires d’une netlist de circuit. Il décrit comment le circuit est dessiné sous forme de schéma et ce que signifient ses parties, tandis que la netlist seule définit le circuit. Ce document est la norme de la version 0.4 du langage.

- Le texte anglais est normatif. Ses traductions, nommées `rnl-0.4.<lang>.md` d’après une étiquette de langue telle que `zh` ou `ja`, sont informatives ; en cas de divergence avec une traduction, le texte anglais prévaut.
- La liste de mots `rnl-words-0.4.json` et son schéma `rnl-words-0.4.schema.json` font partie de cette norme (5.3, Annexe A).
- Les principes de RNL figurent dans `rich-netlist.md` (en anglais, texte faisant foi ; traductions : `rich-netlist.<lang>.md`) ; la présente norme s’y réfère sous le nom de « Principes ».
- Les versions 0.x ne font aucune promesse de compatibilité entre elles (16.1).
- Ce texte révise la version 0.3 selon le projet de version 0.4 du 2026-11-19 ; l’Annexe D en énumère les modifications.

**Changements dans cette révision de 0.4**, dont chacun peut changer la lecture d’un fichier écrit auparavant :

1. Les enregistrements de niveau supérieur d’un fichier inclus sont des enregistrements du niveau qui l’inclut (6.1). Ses règles y agissent, ses noms en `$` et en `%` sont ceux de ce niveau, et la place de la ligne d’inclusion les ordonne (2.6).
2. Un nom qu’un fichier postérieur lie à nouveau prend le dessus, avec une indication (6.6).
3. Parmi les enregistrements du solveur de plusieurs fichiers d’une chaîne d’inclusion, ceux du fichier le plus haut prennent effet (17).
4. Enregistrements de commentaire, `type="comment"` (2.10).
5. `circuit` sur les enregistrements du solveur : un enregistrement dont le circuit a changé ne prend pas effet (17).
6. Dans un enregistrement du solveur, un nom introuvable est un avertissement, non une erreur (7.6, 17).
7. La vérification `numbering` de 5.9 est calculée avec FNV-1a au lieu de SHA-256. Dans un fichier écrit auparavant, les instructions numérotées sont inactives jusqu’à ce que ses niveaux soient résolus à nouveau.
8. `hash` n’est plus qu’une indication d’outil ; la norme ne décrit plus ce qu’il couvre (17).
9. La norme ne nomme plus de suffixes de fichier ; le langage dans lequel un fichier commence, et le fait qu’il soit ou non un fichier de paquet, sont des entrées fournies à l’outil (2.2, 2.7).
10. Une longue valeur de chaîne s’écrit en morceaux : à l’intérieur des parenthèses et crochets, des chaînes écrites comme valeur et séparées seulement par des espaces blancs et des commentaires forment une seule chaîne (3.7). Un en-tête d’enregistrement peut aussi en contenir : c’est le seul changement de la forme externe (16.1).
11. L’enregistrement d’en-tête d’un fichier inclus complète le niveau qui l’inclut : un paquet d’un nom dont ce niveau n’a aucun compte comme écrit dans son enregistrement d’en-tête, et ses règles y agissent aussi ; de plusieurs fichiers inclus qui écrivent un même nom, le premier dans l’ordre de lecture (16.3).
