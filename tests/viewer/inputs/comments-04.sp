* Comment records of a 0.4 file (2.10): threads, marks of each kind, an anchor not found and one not placed
* @RNL(type="header") { @VERSION("0.4")}
R1 a 0 1k
R2 a b 1k
R3 b 0 1k
R4 b 0 1k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(8, 0);
*   #R3 @PLACE(16, 0)
* }
* @RNL(type="comment", anchor="#R1", id="c1", by="reviewer", time="2026-12-07T10:02Z", text="Why 1k here?") {
*   @RECTANGLE {(-2, -3) (2, 3)};
* }
* @RNL(type="comment", reply="c1", id="c2", by="agent", time="2026-12-07T10:30Z", text="It sets the bias.\\Changed nothing.") {}
* @RNL(type="comment", reply="c2", id="c3", by="reviewer", time="2026-12-07T11:00Z", status="resolved", text="Fine.") {}
* @RNL(type="comment", anchor="#R2", id="c4", by="reviewer", time="2026-12-07T10:05Z", text="Tap here") {
*   (0, 2) @CIRCLE(radius=0.5);
*   (1, 3) @TEXT("tap", size=1)
* }
* @RNL(type="comment", id="c5", by="reviewer", time="2026-12-07T10:06Z", text="Move R3 to the right") {
*   @LINE(arrow="end") {(16, -4) (22, -4)};
*   @ELLIPSE {(14, -2) (18, 2)};
*   @ARC {(10, 4) (12, 6) (14, 4)};
*   @BEZIER {(0, 6) (2, 8) (4, 4) (6, 6)}
* }
* @RNL(type="comment", anchor="&b", id="c6", time="2026-12-07T10:07Z", text="This net is long") {
*   @RECTANGLE {(7, -1) (17, 1)};
* }
* @RNL(type="comment", anchor="#R9", id="c7", by="reviewer", time="2026-12-07T10:08Z", text="Where did R9 go?") {}
* @RNL(type="comment", anchor="#R4", id="c8", by="reviewer", time="2026-12-07T10:09Z", text="Place R4") {
*   @RECTANGLE {(-1, -1) (1, 1)};
* }
.end
