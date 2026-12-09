<!-- translated from en/front.md sha256:fd1dbc27209a -->

# RNL-Sprachstandard, Version 0.4

RNL (Rich Netlist) wird in den Kommentaren einer Schaltungsnetzliste geschrieben. Sie beschreibt, wie die Schaltung als Schaltplan gezeichnet wird und was ihre Teile bedeuten, während allein die Netzliste die Schaltung definiert. Dieses Dokument ist der Standard der Version 0.4 der Sprache.

- Der englische Text ist normativ. Seine Übersetzungen, benannt `rnl-0.4.<lang>.md` nach einem Sprachtag wie `zh` oder `ja`, sind informativ; bei Abweichungen gilt der englische Text.
- Die Wortliste `rnl-words-0.4.json` und ihr Schema `rnl-words-0.4.schema.json` sind Teil dieses Standards (5.3, Anhang A).
- Die Prinzipien von RNL stehen in `rich-netlist.md` (englisch, maßgeblich; Übersetzungen: `rich-netlist.<lang>.md`); dieser Standard verweist darauf als „Prinzipien“.
- Versionen 0.x geben keine Zusicherung gegenseitiger Kompatibilität (16.1).
- Dieser Text überarbeitet Version 0.3 gemäß dem Entwurf der Version 0.4 vom 2026-11-19; Anhang D führt die Änderungen auf.

**Änderungen in dieser Überarbeitung von 0.4**, von denen jede das Lesen einer zuvor geschriebenen Datei ändern kann:

1. Die Einträge der obersten Ebene einer eingebundenen Datei sind Einträge der Ebene, die sie einbindet (6.1). Ihre Regeln wirken dort, ihre `$`- und `%`-Namen sind die dieser Ebene, und die Stelle der Einbindungszeile ordnet sie (2.6).
2. Ein Name, den eine spätere Datei erneut bindet, überschreibt, mit einem Hinweis (6.6).
3. Von den Einträgen des Solvers aus mehreren Dateien einer Einbindungskette werden die der obersten Datei wirksam (17).
4. Kommentareinträge, `type="comment"` (2.10).
5. `circuit` an Einträgen des Solvers: ein Eintrag, dessen Schaltung sich geändert hat, hat keine Wirkung (17).
6. In einem Eintrag des Solvers ist ein nicht gefundener Name eine Warnung, kein Fehler (7.6, 17).
7. Die `numbering`-Prüfung aus 5.9 wird mit FNV-1a statt mit SHA-256 berechnet. Bei einer zuvor geschriebenen Datei sind die nummerierten Anweisungen aus, bis ihre Ebenen erneut gelöst werden.
8. `hash` ist nur noch ein Hinweis eines Werkzeugs; der Standard beschreibt nicht mehr, was er abdeckt (17).
9. Der Standard nennt keine Dateiendungen mehr; die Sprache, in der eine Datei beginnt, und ob sie eine Paketdatei ist, sind Eingaben an das Werkzeug (2.2, 2.7).
10. Ein langer Zeichenkettenwert wird in Stücken geschrieben: Innerhalb von Klammern sind Zeichenketten, die als Wert geschrieben und nur durch Leerraum und Kommentare getrennt sind, eine Zeichenkette (3.7). Auch ein Eintragskopf darf eine solche enthalten: die einzige Änderung der äußeren Form (16.1).
11. Der Kopfeintrag einer eingebundenen Datei ergänzt die Ebene, die sie einbindet: ein Paket eines Namens, von dem jene Ebene keines hat, zählt als in deren Kopfeintrag geschrieben, und seine Regeln wirken auch dort; schreiben mehrere eingebundene Dateien einen Namen, gilt die erste in der Lesereihenfolge (16.3).
