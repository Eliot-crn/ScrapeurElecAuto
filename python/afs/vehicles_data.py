"""Marques, modèles et codes moteurs pour reconnaître le véhicule dont parle un message.

Format des modèles : séparés par des virgules. Un modèle préfixé par « ? » est ambigu
(nombre, mot courant…) : il n'est retenu que si la marque est citée dans le même texte.
"""

MAKES_RAW = {
    "Peugeot": ("peugeot, pigeot, pijo, بيجو, بيجو, пежо", "?106, ?107, ?108, ?205, ?206, ?207, ?208, ?2008, ?301, ?306, ?307, ?308, ?3008, "
                "?405, ?406, ?407, ?408, ?4007, ?4008, ?5008, ?508, ?605, ?607, ?806, ?807, ?partner, ?expert, ?boxer, "
                "bipper, rifter, ?traveller, rcz, ?ion, ?e-208, ?e-2008"),
    "Citroën": ("citroen, citroën, سيتروين, ستروين, ситроен", "?c1, ?c2, ?c3, c3 picasso, c3 aircross, ?c4, c4 picasso, grand c4 picasso, c4 cactus, "
                "c4 aircross, ?c5, c5 aircross, ?c6, ?c8, c-elysee, c elysee, ?ds3, ?ds4, ?ds5, xsara, xsara picasso, xantia, "
                "saxo, berlingo, jumpy, jumper, nemo, spacetourer, ?zx, ?ax, ?bx, ?xm, ?evasion, ami"),
    "DS": ("ds automobiles", "?ds3, ?ds4, ?ds5, ?ds7, ?ds9"),
    "Renault": ("renault, رينو, رونو, рено", "clio, symbol, كليو=clio, سامبول=symbol, سيمبول=symbol, ميجان=megane, كانقو=kangoo, логан=logan, thalia, megane, scenic, grand scenic, laguna, ?espace, kangoo, trafic, ?master, "
                "twingo, captur, kadjar, koleos, fluence, latitude, talisman, safrane, vel satis, modus, zoe, arkana, "
                "austral, ?express, ?r19, ?r21, ?r25, ?r5, ?r9, ?r11, ?alaskan, ?wind"),
    "Dacia": ("dacia, داسيا, дачия", "logan, sandero, duster, لوجان=logan, لوغان=logan, سانديرو=sandero, داستر=duster, дастер=duster, сандеро=sandero, lodgy, dokker, jogger, ?spring, ?solenza, bigster"),
    "Volkswagen": ("volkswagen, vw, volks, فولكس فاجن, فولكسفاجن, فولسفاجن, фольксваген", "golf, polo, passat, غولف=golf, جولف=golf, بولو=polo, باسات=passat, гольф=golf, поло=polo, пассат=passat, jetta, touran, tiguan, touareg, sharan, caddy, transporter, "
                   "crafter, amarok, ?up, lupo, ?fox, bora, beetle, scirocco, arteon, t-roc, t-cross, taigo, ?id.3, ?id.4, "
                   "?eos, phaeton, ?vento, multivan, caravelle, ?california, ?t4, ?t5, ?t6, ?lt"),
    "Audi": ("audi, اودي, ауди", "?a1, ?a2, ?a3, ?a4, ?a5, ?a6, ?a7, ?a8, ?q2, ?q3, ?q5, ?q7, ?q8, ?tt, ?r8, ?s3, ?s4, ?rs3, ?rs4, "
             "?rs6, ?e-tron, allroad, ?80, ?100"),
    "Seat": ("seat, سيات, сеат", "ibiza, leon, ?toledo, ?altea, ?cordoba, ?alhambra, ateca, arona, tarraco, ?exeo, ?mii, ?arosa"),
    "Cupra": ("cupra", "formentor, born, ?leon, ?ateca"),
    "Skoda": ("skoda, škoda, سكودا, шкода", "octavia, fabia, superb, ?rapid, ?yeti, kodiaq, karoq, kamiq, ?roomster, ?citigo, ?scala, enyaq"),
    "BMW": ("bmw, bimmer, beemer, بي ام دبليو, بي ام, бмв", "?serie 1, ?serie 3, ?serie 5, ?serie 7, ?x1, ?x2, ?x3, ?x4, ?x5, ?x6, ?x7, ?z3, ?z4, ?i3, ?i8, "
            "?m3, ?m5, ?e36, ?e39, ?e46, ?e60, ?e61, ?e65, ?e70, ?e81, ?e87, ?e90, ?e91, ?e92, ?e83, ?e53, ?f10, ?f11, ?f20, "
            "?f30, ?f31, ?f15, ?f25, ?g20, ?g30, ?g01, ?g05, ?116d, ?118d, ?120d, ?318d, ?320d, ?325d, ?330d, ?520d, ?525d, "
            "?530d, ?320i, ?118i"),
    "Mini": ("mini cooper, mini", "?cooper, countryman, clubman, paceman, ?r50, ?r53, ?r56, ?f56"),
    "Mercedes-Benz": ("mercedes, mercedes-benz, merco, benz, mb, مرسيدس, мерседес", "?classe a, ?classe b, ?classe c, ?classe e, ?classe s, ?classe g, "
                      "?classe m, ?classe v, ?a-class, ?b-class, ?c-class, ?e-class, ?s-class, ?g-class, ?ml, ?gla, ?glb, ?glc, "
                      "?gle, ?gls, ?cla, ?cls, ?clk, ?slk, ?sprinter, vito, viano, citan, ?vaneo, ?w124, ?w168, ?w169, ?w176, "
                      "?w202, ?w203, ?w204, ?w205, ?w210, ?w211, ?w212, ?w213, ?w220, ?w221, ?w222, ?w163, ?w164, ?w166, ?x204, "
                      "?w906, ?w639, ?w447, ?c200, ?c220, ?e220, ?e270, ?ml270, ?a180, ?b180"),
    "Opel": ("opel, vauxhall, اوبل, опель", "corsa, astra, vectra, zafira, insignia, ?omega, tigra, agila, meriva, mokka, ?adam, ?karl, "
             "ampera, crossland, grandland, combo, movano, vivaro, ?frontera, ?kadett, ?calibra, ?signum, ?antara"),
    "Ford": ("ford, فورد, форд", "fiesta, focus, mondeo, ?ka, kuga, c-max, s-max, galaxy, transit, ranger, ?fusion, ecosport, ?puma, "
             "?escape, explorer, ?edge, f-150, f150, mustang, ?b-max, tourneo, ?courier, ?expedition, ?taurus, ?bronco"),
    "Fiat": ("fiat, فيات, фиат", "?panda, ?punto, grande punto, ?500, 500x, 500l, ?uno, ?tipo, doblo, ducato, ?bravo, ?stilo, ?croma, "
             "?multipla, ?idea, ?linea, ?palio, ?siena, ?albea, ?fiorino, ?qubo, ?scudo, ?seicento, ?talento, ?fullback, ?egea"),
    "Alfa Romeo": ("alfa romeo, alfa", "giulietta, mito, ?giulia, stelvio, ?147, ?156, ?159, ?166, brera, ?spider, tonale, ?gt"),
    "Lancia": ("lancia", "ypsilon, ?delta, ?musa, ?thesis, ?lybra"),
    "Toyota": ("toyota, تويوتا, тойота", "corolla, yaris, كورولا=corolla, كامري=camry, يارس=yaris, هايلكس=hilux, لاند كروزر=land cruiser, королла=corolla, камри=camry, auris, avensis, rav4, rav 4, land cruiser, hilux, prius, camry, ?aygo, verso, "
               "c-hr, chr, ?previa, ?celica, ?supra, ?starlet, ?carina, ?fortuner, ?highlander, ?tundra, ?tacoma, ?sienna, "
               "?corona, ?hiace, ?urban cruiser, ?gt86, ?iq"),
    "Lexus": ("lexus, لكزس, лексус", "?is200, ?is250, ?is300, ?rx300, ?rx400h, ?rx450h, ?gs300, ?ls400, ?nx, ?ux, ?ct200h"),
    "Nissan": ("nissan, نيسان, ниссан", "micra, juke, qashqai, صني=sunny, قشقاي=qashqai, باترول=patrol, альмера=almera, x-trail, navara, ?patrol, ?sunny, almera, primera, tiida, pathfinder, "
               "murano, ?note, ?leaf, ?pulsar, ?terrano, ?navara, ?np300, ?pixo, ?kubistar, ?primastar, ?interstar, "
               "?350z, ?370z, ?gt-r, ?altima, ?maxima, ?sentra, ?rogue, ?frontier, ?titan"),
    "Infiniti": ("infiniti", "?q30, ?q50, ?q70, ?qx50, ?qx70, ?fx35, ?g35, ?g37"),
    "Honda": ("honda, هوندا, хонда", "civic, accord, سيفيك=civic, اكورد=accord, ?jazz, cr-v, crv, hr-v, ?fr-v, ?city, ?insight, ?legend, ?prelude, ?s2000, ?pilot, "
              "?odyssey, ?fit"),
    "Hyundai": ("hyundai, هيونداي, هيونداى, хендай, хёндай, хендэ, хундай", "?accent, اكسنت=accent, النترا=elantra, توسان=tucson, سوناتا=sonata, ?atos, ?i10, ?i20, ?i30, ?i40, ix35, ix20, tucson, santa fe, ?getz, elantra, sonata, "
                "?h1, ?h100, ?h-1, ?creta, ?kona, ?veloster, ?matrix, ?terracan, ?grand i10, ?bayon, ?azera, ?genesis"),
    "Kia": ("kia, كيا, киа", "picanto, ?rio, بيكانتو=picanto, سبورتاج=sportage, سيراتو=cerato, спортейдж=sportage, cee'd, ceed, sportage, sorento, ?carens, ?soul, ?optima, ?cerato, ?venga, ?carnival, "
            "stonic, ?niro, ?stinger, ?k2700, ?pregio, ?seltos, ?sonet, ?xceed, ?k5"),
    "Chevrolet": ("chevrolet, chevy, شيفروليه, شفروليه, شفرولية, шевроле", "aveo, ?spark, افيو=aveo, سبارك=spark, اوبترا=optra, كروز=cruze, ?cruze, optra, ?lacetti, captiva, ?sail, ?malibu, ?camaro, ?corvette, "
                  "?silverado, ?tahoe, ?suburban, ?colorado, ?equinox, ?trax, ?orlando, ?epica, ?kalos, ?matiz, ?impala, ?s10"),
    "Daewoo": ("daewoo", "?matiz, ?lanos, ?nubira, ?leganza, ?kalos, ?tacuma, ?espero, ?nexia, ?cielo"),
    "Mitsubishi": ("mitsubishi, ميتسوبيشي, متسوبيشي, мицубиси", "pajero, ?l200, outlander, ?lancer, ?colt, asx, ?space star, ?galant, ?carisma, ?eclipse, "
                   "?montero, ?canter, ?evo"),
    "Mazda": ("mazda, مازدا, мазда", "?mazda2, ?mazda3, ?mazda5, ?mazda6, cx-3, cx-5, cx-7, cx-30, ?mx-5, ?rx-8, ?bt-50, ?323, ?626, ?premacy, "
              "?tribute"),
    "Suzuki": ("suzuki, سوزوكي, сузуки", "swift, vitara, grand vitara, ?jimny, ?alto, ?celerio, ?sx4, ?splash, ?baleno, ?ignis, ?wagon r, ?liana, "
               "?s-cross, ?dzire, ?maruti"),
    "Subaru": ("subaru", "impreza, forester, outback, legacy, ?wrx, ?xv, ?brz, ?levorg"),
    "Isuzu": ("isuzu", "?d-max, ?dmax, ?trooper, ?rodeo, ?npr, ?nqr, ?elf"),
    "Volvo": ("volvo", "?v40, ?v50, ?v60, ?v70, ?v90, ?s40, ?s60, ?s80, ?s90, ?xc40, ?xc60, ?xc70, ?xc90, ?c30, ?850, ?940, "
              "?fh, ?fm, ?fl"),
    "Land Rover": ("land rover, land-rover, landrover, range rover, لاند روفر, рейндж ровер, ленд ровер", "defender, discovery, freelander, range rover, evoque, "
                   "velar, ?sport"),
    "Jaguar": ("jaguar", "?xf, ?xj, ?xe, ?x-type, ?s-type, ?f-pace, ?e-pace, ?f-type"),
    "Jeep": ("jeep", "wrangler, cherokee, grand cherokee, compass, renegade, ?patriot, ?commander, ?liberty, gladiator"),
    "Dodge": ("dodge", "?ram, ?caliber, ?journey, ?durango, ?charger, ?challenger, ?nitro, ?dakota, ?avenger"),
    "Chrysler": ("chrysler", "?voyager, ?300c, ?pt cruiser, ?sebring, ?pacifica"),
    "Porsche": ("porsche", "cayenne, macan, panamera, ?911, ?boxster, ?cayman, ?taycan, ?996, ?997, ?991, ?992, ?986, ?987"),
    "Tesla": ("tesla", "?model s, ?model 3, ?model x, ?model y, ?cybertruck"),
    "Smart": ("smart", "?fortwo, ?forfour, ?roadster"),
    "Saab": ("saab", "?9-3, ?9-5, ?900, ?9000"),
    "SsangYong": ("ssangyong, ssang yong", "?rexton, ?kyron, ?korando, ?actyon, ?tivoli, ?musso, ?rodius"),
    "Chery": ("chery, شيري, чери", "?tiggo, ?arrizo, ?qq, ?fulwin"),
    "Geely": ("geely, جيلي, джили", "?emgrand, ?coolray, ?atlas, ?ck"),
    "Great Wall": ("great wall, gwm, haval", "?wingle, ?hover, ?h6, ?jolion, ?steed, ?poer"),
    "BYD": ("byd", "?atto 3, ?dolphin, ?seal, ?tang, ?han, ?f3"),
    "MG": ("mg motor, morris garages", "?zs, ?hs, ?mg4, ?mg5"),
    "JAC": ("jac motors, jac", "?s3, ?j7, ?t8"),
    "DFSK": ("dfsk, dongfeng", "?glory, ?580"),
    "Baic": ("baic", "?x35, ?x55"),
    "Changan": ("changan", "?cs35, ?cs55, ?alsvin"),
    "Lada": ("lada, ваз, vaz, лада", "?niva, ?granta, ?vesta, ?kalina, ?priora, ?samara, ?largus, ?2107, ?2110, ?xray"),
    "Proton": ("proton", "?saga, ?persona, ?wira, ?x70"),
    "Tata": ("tata", "?indica, ?nexon, ?safari, ?xenon"),
    "Iveco": ("iveco", "?daily, ?eurocargo, ?stralis, ?trakker"),
    "MAN": ("man truck, man tgx, man tgs, man tga, man tgl", "?tgx, ?tgs, ?tga, ?tgl, ?tgm"),
    "Scania": ("scania", "?r420, ?r450, ?r500, ?g410, ?p310, ?s500"),
    "DAF": ("daf", "?xf, ?cf, ?lf, ?xf105, ?xf106"),
    "Renault Trucks": ("renault trucks, renault premium, renault magnum", "?premium, ?magnum, ?kerax, ?midlum, ?t460, ?t480"),
    "Freightliner": ("freightliner", "?cascadia, ?columbia, ?century, ?m2"),
    "Kenworth": ("kenworth", "?t680, ?t800, ?w900"),
    "Peterbilt": ("peterbilt", "?579, ?389, ?387"),
    "Mack": ("mack trucks", "?anthem, ?granite, ?pinnacle"),
    "Caterpillar": ("caterpillar", "?c7, ?c13, ?c15"),
    "John Deere": ("john deere", ""),
    "Case IH": ("case ih", ""),
    "New Holland": ("new holland", ""),
    "Claas": ("claas", ""),
    "Massey Ferguson": ("massey ferguson", ""),
    "Yamaha": ("yamaha", "?tmax, ?mt-07, ?r1, ?r6"),
    "Kawasaki": ("kawasaki", "?ninja, ?z900"),
    "KTM": ("ktm", "?duke"),
    "Ducati": ("ducati", "?monster, ?panigale, ?multistrada"),
    "Harley-Davidson": ("harley-davidson, harley", ""),
    "Piaggio": ("piaggio", "?vespa, ?mp3, ?porter"),
}

# Codes moteur courants (recherche sensible à la casse sur le texte original)
ENGINE_CODES = (
    # BMW
    r"N4[3567][A-Z]?\d{0,2}|N5[2-7][A-Z]?\d{0,2}|N6[23]|N7[34]|N1[2-8]|N2[06]|B3[78]|B4[6-8]|B5[78]|M4[0-7]|M5[2-7]|S5[2-8]|S6[3-5]|"
    # Mercedes
    r"OM\s?6[0-9]{2}|OM\s?47[0-9]|OM\s?93[0-9]|M\s?2(?:6[0-9]|7[0-9]|8[0-9])|M\s?1(?:1[0-9]|3[0-9])|"
    # PSA
    r"DV[456][A-Z]{0,5}|DW1[02][A-Z]{0,5}|DW8[A-Z]?|EP[36][A-Z]{0,4}|EB[02][A-Z]{0,4}|EW1[02][A-Z]{0,4}|ES9[A-Z]{0,2}|TU[1-5][A-Z]{0,3}|"
    # Renault / Nissan
    r"K9K|K4[JM]|K7[JM]|F4[PR]|F9Q|F8Q|M9[RT]|R9M|H4[DJM]|H5[FH]|H9M|G9[TU]|D4F|D7F|M4R|V9X|YD25|QR2[05]|HR1[0-6]|MR20|"
    # Toyota
    r"[12]KD|[12]AD|1ND|1CD|[12]ZZ|[12]ZR|[12]NZ|[12]GD|1VD|2TR|1HD|1HZ|3S-?GE|"
    # Hyundai / Kia
    r"D4F[AB]|D4E[AB]|D4H[ABC]|D4CB|G4F[ACDJ]|G4K[DEJ]|G4N[AB]|"
    # GM / Opel
    r"[ABZ]1[3-9]D[TH][A-Z]{1,2}|[ABZ]2[02]D[TH][A-Z]{1,2}|[ABZ]1[0-8]X[A-Z]{1,3}|"
    # Fiat
    r"1\.3\s?M(?:ulti)?J(?:et|TD)|"
    # Ford
    r"TDCi|Duratorq|Duratec|EcoBoost|Zetec|"
    # VAG (codes les plus fréquents)
    r"ASZ|AXR|ATD|AJM|ARL|AWX|AVF|AVB|BKC|BXE|BLS|BKD|AZV|BMM|BMP|BMR|BRE|BKP|BHW|BPW|BMN|CAYC|CAYB|CBAB|CBDB|CFFB|CFHC|"
    r"CLHA|CRBC|DFGA|CJSA|CZEA|CAXA|BWA|CDAA|CCZA|AWP|AUQ|AGR|AHF|ALH|ASV|CAGA|CAHA|CGLC|CDNC|CHHB|CJXC|DADA|DKZA"
)

ENGINE_TECH = (
    r"TDI|TFSI|TSI|FSI|HDI|e-?HDI|BlueHDI|dCi|CDTI|CRDi|CDI|TDCi|JTDm?|MultiJet|M-?Jet|D-?4D|i-?VTEC|VTEC|i-?DTEC|"
    r"i-?CTDi|DI-?D|DID|TDV6|TDV8|SDV6|VTi|THP|PureTech|TCe|EcoBoost|Ecotec|SKYACTIV(?:-?[DG])?|CRD|TDS?|SDI|GTI|GTD|"
    r"T-?Jet|16V|8V|V6|V8|GPL|LPG|CNG|Hybrid|Hybride|BlueTEC|BlueMotion|DPF|d|i|T|D|L"
)
