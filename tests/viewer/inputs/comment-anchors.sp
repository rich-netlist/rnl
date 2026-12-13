* Comment anchors on a symbol, a wire, a group and a point
* @RNL(type="header") { @VERSION("0.4") }
R1 a b 1k
R2 b c 2k
R3 c 0 3k
R4 c 0 4k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 4) => @ORIENT("R90");
*   #R3 @PLACE(20, 0);
*   #R4 @PLACE(20, -8);
*   &b @WIRE(mode="horizontal-vertical") {#R1:2 #R2:1};
*   %pair = {#R3 #R4} @GROUP
* }
* @RNL(type="comment", anchor="#R2", id="part", text="Check the feedback resistor.") {}
* @RNL(type="comment", anchor="#R1", id="point", text="Measure here.") { (0, 0) @CIRCLE(radius=0.5) }
* @RNL(type="comment", anchor="&b", id="wire", text="Check this connection.") {}
* @RNL(type="comment", anchor="%pair", id="pair", text="Match the two resistors.") {}
* @RNL(type="comment", id="free", text="Probe here.") { (4, -6) @CIRCLE(radius=0.5) }
* @RNL(type="comment", anchor="#R4", id="a", text="First thread") {}
* @RNL(type="comment", anchor="#R4", id="b", text="Second thread") { (0, 0) @CIRCLE(radius=1.5) }
.end
