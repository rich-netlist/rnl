* OTA 5T avec polarisation - Visite du viewer RNL
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4")}
.model nch nmos level=1 vto=0.5 kp=100u lambda=0.05
.model pch pmos level=1 vto=-0.5 kp=100u lambda=0.05

.subckt bias_gen vbias vdd vss
Rref vdd vbias 20k
Mb vbias vbias vss vss nch W=8u L=1u
* @RNL {
*   %bias_sym = @DEFINE-SYMBOL {
*     %vdd = (0, 3) @PIN(terminal="vdd", direction="up");
*     %vss = (0, -3) @PIN(terminal="vss", direction="down");
*     %vbias = (4, 0) @PIN(terminal="vbias", direction="right");
*     (0, 0) @RECTANGLE(width=6, height=4);
*     @LINE {(0, 3) (0, 2)};
*     @LINE {(0, -2) (0, -3)};
*     @LINE {(3, 0) (4, 0)};
*     ? @TEXT("${name}", key="name", halign="middle", valign="bottom") => @PLACE(0, 0.2);
*     ? @TEXT("${model}", key="sub", size=0.75, bold=false, halign="middle", valign="top") => @PLACE(0, -0.2)
*   };
*   /* # refers to this subcircuit level */
*   # @SET-SYMBOL %bias_sym;
*   &vdd @ADD-TO $SUPPLY_NET_SET;
*   &vss @ADD-TO $GROUND_NET_SET;
*   # @SELECT-NET(port=true) => @REMOVE-FROM $PORT_FILL_SET;
*   %p_vbias = $IO_PORT @ATTACH &vbias;
*   %bias_branch = {#Rref #Mb} @AS $BRANCH;
*   %diode = #Mb @AS $DIODE_CONNECTED;
*   %bias_core = {#Rref #Mb} @AS $BIAS_CIRCUIT;
*   {#Rref:p #Mb:d} @CURRENT("in");
*   {#Rref:n #Mb:s} @CURRENT("out");
*   &vbias @ROUTE-NET;
*   #Mb:g @ORIENT("left");
*   {%bias_branch %p_vbias} @ORDER("left-to-right");
*   #Rref::position @TEXT("\textbf{Sous-circuit : bias\_gen}", dx=8, dy=9, halign="middle", valign="bottom") => @SET-STYLE $title;
*   #Rref::position @TEXT("\textbf{Niveau parent}\\\textbf{Ctrl+E} ou \textbf{Backspace}\\pour remonter au niveau parent", dx=10, dy=2, halign="start", valign="middle") => @SET-STYLE $guide;
*   #Mb::position @TEXT("\textbf{Inspecter ce niveau}\\\textbf{4} : voir le symbole\\\textbf{Ctrl+R} / \textbf{Shift+R} : utilisations et courant", dx=10, dy=-1, halign="start", valign="middle") => @SET-STYLE $guide
* }
* @RNL(type="generated", priority="high", author="rnl-solver 0.1", hash="sig2:f09b930ca2d266f1.57016ab276ebec6e", circuit="d8f2ee19e5887167", numbering="5962c964a5dab9de") {
*   %ground_stub_Mb_s = $GROUND_STUB @ATTACH(gap=3) #Mb::s;
*   %supply_stub_Rref_p = $SUPPLY_STUB @ATTACH(gap=3) #Rref::p;
*   %rt1 = (0, 5);
*   #Rref @PLACE(0, 10) => @ORIENT("R0");
*   #Mb @PLACE(0, 0) => @ORIENT("R0");
*   %p_vbias @PLACE(2, 5) => @ORIENT("MY");
*   %bias_branch @PLACE(0, 4.27);
*   %#1 @PLACE(0, 10);
*   %diode @PLACE(0, 10);
*   %bias_core @PLACE(0, 10);
*   %ground_stub_Mb_s @PLACE(0, 10);
*   %ground_stub_Mb_s::g @PLACE(0, -4) => @ORIENT("R0");
*   %supply_stub_Rref_p @PLACE(0, 10);
*   %supply_stub_Rref_p::s @PLACE(0, 14) => @ORIENT("R0");
*   &vbias @WIRE(mode="straight") {#Mb::g (-4, 0) (-4, 5) %rt1};
*   &vbias @WIRE(mode="straight") {#Mb::d %rt1};
*   &vbias @WIRE(mode="straight") {%rt1 #Rref::n};
*   &vbias @WIRE(mode="straight") {%rt1 %p_vbias::pin};
*   $JUNCTION @ATTACH %rt1 => @PLACE(0, 5)
* }
.ends bias_gen

XBIAS vbias vdd vss bias_gen
M1 mir inp tail vss nch W=4u L=0.5u
M2 out inn tail vss nch W=4u L=0.5u
M3 mir mir vdd vdd pch W=8u L=0.5u
M4 out mir vdd vdd pch W=8u L=0.5u
M5 tail vbias vss vss nch W=8u L=1u
CL out vss 1p
* @RNL {
*   $guide = @DEFINE-STYLE(textcolor="#243447", size=0.82, bold=false) {};
*   $title = @DEFINE-STYLE(textcolor="#1d1d1f", size=1.15, bold=true) {};
*   &vdd @ADD-TO $SUPPLY_NET_SET;
*   &vss @ADD-TO $GROUND_NET_SET;
*   &vbias @ADD-TO $BIAS_NET_SET;
*   %dp = #M1(left) #M2(right) #M5(tail) @AS $DIFFERENTIAL_PAIR_N;
*   %load = #M3(ref) #M4(out) @AS $CURRENT_MIRROR_P;
*   %amp = %dp(transconductor) %load(load) @AS $TRANSCONDUCTOR_Z_AMPLIFIER;
*   %left = {#M3 #M1} @AS $BRANCH;
*   %right = {#M4 #M2} @AS $BRANCH;
*   {#M1:d #M2:d #M3:s #M4:s #M5:d #XBIAS:vdd} @CURRENT("in");
*   {#M1:s #M2:s #M3:d #M4:d #M5:s #XBIAS:vss} @CURRENT("out");
*   {&mir &tail &out} @ROUTE-NET;
*   #M3:g @ORIENT("right");
*   #M4:g @ORIENT("left");
*   #M5:g @ORIENT("left");
*   {#XBIAS #CL} @ORIENT("R0");
*   #XBIAS %amp @DISTANCE("left-to-right", min=16);
*   %amp #CL @DISTANCE("left-to-right", min=8);
*   {#M5 #XBIAS} @ALIGN("y");
*   {%dp::position #CL} @ALIGN("y");
*   %dp::position @TEXT("\textbf{OTA 5T - Visite du viewer RNL}", dx=0, dy=23, halign="middle", valign="bottom") => @SET-STYLE $title;
*   %dp::position @TEXT("\textbf{Utilisations et sens du courant}\\\textbf{Ctrl+R} : Afficher les utilisations (cadres et rôles)\\\textbf{Shift+R} : Afficher le sens du courant", dx=0, dy=17, halign="middle", valign="bottom") => @SET-STYLE $guide;
*   #XBIAS::position @TEXT("\textbf{Sous-circuit}\\Cliquer XBIAS, \textbf{E} ou \textbf{Enter} : ouvrir\\\textbf{Ctrl+E} / \textbf{Backspace} : niveau parent", dx=-4, dy=10, halign="middle", valign="bottom") => @SET-STYLE $guide;
*   #XBIAS::position @TEXT("\textbf{Chevelu}\\\textbf{L} : Afficher le chevelu\\liens pointillés : vbias, vdd, vss", dx=0, dy=-10, halign="middle", valign="top") => @SET-STYLE $guide;
*   #CL::position @TEXT("\textbf{Nets}\\\textbf{N} : Afficher les noms des nets (ou survol)\\Cliquer un fil ou une broche : surligner", dx=5, dy=1, halign="start", valign="middle") => @SET-STYLE $guide;
*   #M5::position @TEXT("\textbf{Résoudre et Contraintes}\\\textbf{7} > Contraintes : cliquer pour encadrer\\\textbf{F9} : Résoudre en aperçu", dx=0, dy=-10, halign="middle", valign="top") => @SET-STYLE $guide;
*   #M5::position @TEXT("\textbf{Panneaux latéraux (1-8) :} 1 Bibliothèque | 2 Netlist | 3 Hiérarchie | 4 Symbole\\5 Utilisation | 6 Non dessinés | 7 Résoudre | 8 Commentaires\\Commentaires : \textbf{C}/\textbf{R}/\textbf{A}/\textbf{P}  ·  Mode minimal : \textbf{M}  ·  \textbf{Aide > Raccourcis clavier}", dx=0, dy=-17, halign="middle", valign="top") => @SET-STYLE $guide
* }
* @RNL(type="generated", priority="high", author="rnl-solver 0.1", hash="sig2:93859c4b0b9c45e7.36e5538b85ddfa7c", circuit="b74f26b2ecb2aa32", numbering="1b3f5af88e2c2d91") {
*   %ground_stub_XBIAS_vss = $GROUND_STUB @ATTACH(gap=3) #XBIAS::vss;
*   %ground_stub_M5_s = $GROUND_STUB @ATTACH(gap=3) #M5::s;
*   %ground_stub_CL_n = $GROUND_STUB @ATTACH(gap=3) #CL::n;
*   %supply_stub_XBIAS_vdd = $SUPPLY_STUB @ATTACH(gap=3) #XBIAS::vdd;
*   %supply_stub_M3_s = $SUPPLY_STUB @ATTACH(gap=3) #M3::s;
*   %supply_stub_M4_s = $SUPPLY_STUB @ATTACH(gap=3) #M4::s;
*   %bias_stub_XBIAS_vbias = $BIAS_STUB @ATTACH #XBIAS::vbias;
*   %bias_stub_M5_g = $BIAS_STUB @ATTACH #M5::g;
*   %net_label_stub_M1_g = $NET_LABEL_STUB @ATTACH #M1::g;
*   %net_label_stub_M2_g = $NET_LABEL_STUB @ATTACH #M2::g;
*   %rt1 = (23, 2);
*   %rt2 = (18, 10);
*   %rt3 = (23, 14);
*   %rt4 = (28, 10);
*   #XBIAS @PLACE(2, -1) => @ORIENT("R0");
*   #M1 @PLACE(18, 6) => @ORIENT("R0");
*   #M2 @PLACE(28, 6) => @ORIENT("MY");
*   #M3 @PLACE(18, 14) => @ORIENT("MY");
*   #M4 @PLACE(28, 14) => @ORIENT("R0");
*   #M5 @PLACE(23, -1) => @ORIENT("R0");
*   #CL @PLACE(36, 6) => @ORIENT("R0");
*   %dp @PLACE(23, 6);
*   %#1 @PLACE(18, 4);
*   %#2 @PLACE(23, 6);
*   %load @PLACE(2, 14);
*   %amp @PLACE(18, 4);
*   %left @PLACE(18, 4);
*   %#3 @PLACE(18, 4);
*   %right @PLACE(28, -1);
*   %#4 @PLACE(18, 4);
*   %ground_stub_XBIAS_vss @PLACE(18, 4);
*   %ground_stub_XBIAS_vss::g @PLACE(2, -6) => @ORIENT("R0");
*   %ground_stub_M5_s @PLACE(18, 4);
*   %ground_stub_M5_s::g @PLACE(23, -6) => @ORIENT("R0");
*   %ground_stub_CL_n @PLACE(18, 4);
*   %ground_stub_CL_n::g @PLACE(36, 1) => @ORIENT("R0");
*   %supply_stub_XBIAS_vdd @PLACE(18, 4);
*   %supply_stub_XBIAS_vdd::s @PLACE(2, 4) => @ORIENT("R0");
*   %supply_stub_M3_s @PLACE(18, 4);
*   %supply_stub_M3_s::s @PLACE(18, 18) => @ORIENT("R0");
*   %supply_stub_M4_s @PLACE(18, 4);
*   %supply_stub_M4_s::s @PLACE(28, 18) => @ORIENT("R0");
*   %bias_stub_XBIAS_vbias @PLACE(18, 4);
*   %bias_stub_XBIAS_vbias::b @PLACE(6, -1) => @ORIENT("R270");
*   %bias_stub_M5_g @PLACE(18, 4);
*   %bias_stub_M5_g::b @PLACE(20, -1) => @ORIENT("MYR90");
*   %net_label_stub_M1_g @PLACE(18, 4);
*   %net_label_stub_M1_g::l @PLACE(15, 6) => @ORIENT("R0");
*   %net_label_stub_M2_g @PLACE(18, 4);
*   %net_label_stub_M2_g::l @PLACE(31, 6) => @ORIENT("R180");
*   &tail @WIRE(mode="straight") {%rt1 #M5::d};
*   &tail @WIRE(mode="straight") {%rt1 (18, 2) #M1::s};
*   &tail @WIRE(mode="straight") {%rt1 (28, 2) #M2::s};
*   &mir @WIRE(mode="straight") {#M1::d %rt2};
*   &mir @WIRE(mode="straight") {%rt2 #M3::d};
*   &mir @WIRE(mode="straight") {%rt2 (23, 10) %rt3};
*   &mir @WIRE(mode="straight") {#M3::g %rt3};
*   &mir @WIRE(mode="straight") {%rt3 #M4::g};
*   &out @WIRE(mode="straight") {#M2::d %rt4};
*   &out @WIRE(mode="straight") {%rt4 #M4::d};
*   &out @WIRE(mode="straight") {%rt4 (36, 10) #CL::p};
*   $JUNCTION @ATTACH %rt1 => @PLACE(23, 2);
*   $JUNCTION @ATTACH %rt2 => @PLACE(18, 10);
*   $JUNCTION @ATTACH %rt3 => @PLACE(23, 14);
*   $JUNCTION @ATTACH %rt4 => @PLACE(28, 10)
* }
.end
