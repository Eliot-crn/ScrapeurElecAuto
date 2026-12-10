"""Glossaire multilingue de l'électronique et de la réparation automobile.

Sert à trouver les « traductions proches » sans connexion : une recherche sur « démarreur »
trouve aussi « starter motor », « motor de arranque », « Anlasser », « стартер », « مارش »...
Chaque ligne = un concept ; colonnes : fr | en | es | it | pt | de | nl | ar | ru | tr | pl.
"""
import re
from functools import lru_cache

from .stem import stem
from .textnorm import WORD_RE, index_text, is_stopword

LANG_ORDER = ["fr", "en", "es", "it", "pt", "de", "nl", "ar", "ru", "tr", "pl"]

_RAW = """
panne, en panne, problème, souci | breakdown, failure, fault, problem, issue | avería, falla, fallo, problema | guasto, avaria, problema | avaria, defeito, problema | Panne, Defekt, Störung, Problem | storing, defect, probleem | عطل, مشكلة, عطب | неисправность, поломка, проблема | arıza, sorun | awaria, usterka, problem
ne démarre pas, démarre pas, démarrage, démarrer | no start, won't start, wont start, doesn't start, does not start, starting, crank no start | no arranca, arranque, arrancar | non parte, avviamento, avvio | não pega, não liga, arranque, partida | springt nicht an, startet nicht, Starten, Anlassen | start niet, starten | لا يشتغل, ما يشتغل, تشغيل, لا تعمل | не заводится, запуск, пуск, завести | çalışmıyor, marş basmıyor, çalıştırma | nie odpala, nie zapala, rozruch, odpalanie
démarre puis cale, démarre et cale | starts then dies, starts and stalls, starts then stalls | arranca y se apaga | parte e si spegne | pega e morre | springt an und geht aus | start en slaat af | يشتغل ويطفي | заводится и глохнет | çalışıp duruyor | odpala i gaśnie
démarrage difficile, difficile à démarrer, démarre mal | hard start, hard starting, hard to start, long crank | arranque difícil, cuesta arrancar | avviamento difficile, fatica a partire | arranque difícil, dificuldade para pegar | springt schlecht an, schlechtes Anspringen | slecht starten, moeilijk starten | صعوبة التشغيل | плохо заводится, тяжелый запуск | zor çalışıyor, geç çalışıyor | ciężko odpala, trudny rozruch
tourne mais ne démarre pas, lance mais ne démarre pas | cranks but no start, turns over but won't start, cranks but won't start | gira pero no arranca | gira ma non parte | gira mas não pega | dreht aber springt nicht an | draait maar start niet | يدور ولا يشتغل | крутит но не заводится | marş basıyor ama çalışmıyor | kręci ale nie odpala
démarreur ne tourne pas, ne lance pas | no crank, won't crank, does not crank | no gira el motor de arranque | non gira il motorino | não dá arranque | Anlasser dreht nicht | startmotor draait niet | المارش لا يدور | стартер не крутит | marş basmıyor | rozrusznik nie kręci
démarreur | starter, starter motor | motor de arranque, arrancador, burro de arranque | motorino di avviamento | motor de arranque, motor de partida | Anlasser, Starter | startmotor | مارش, سلف, محرك بدء التشغيل | стартер | marş motoru | rozrusznik
batterie | battery | batería | batteria | bateria | Batterie | accu, batterij | بطارية | аккумулятор, АКБ, батарея | akü | akumulator
batterie à plat, batterie déchargée, batterie vide | flat battery, dead battery, battery drain | batería descargada | batteria scarica | bateria descarregada, bateria arriada | Batterie leer, leere Batterie | lege accu | بطارية فاضية | разряжен аккумулятор, сел аккумулятор | akü bitti, akü boşaldı | rozładowany akumulator
alternateur | alternator | alternador | alternatore | alternador | Lichtmaschine, Generator | dynamo, alternator | دينامو, مولد | генератор | alternatör, şarj dinamosu | alternator
charge batterie, recharge | charging | carga | carica, ricarica | carga, carregamento | Ladung, Laden | laden, lading | شحن | зарядка, заряд | şarj | ładowanie
injecteur, injecteurs | injector, injectors | inyector, inyectores | iniettore, iniettori | injetor, injector, bico injetor | Injektor, Einspritzdüse, Düse | injector, verstuiver | بخاخ, انجكتور, رشاش | форсунка, инжектор | enjektör | wtryskiwacz
pompe | pump | bomba | pompa | bomba | Pumpe | pomp | مضخة, طرمبة | насос | pompa | pompa
injection | injection, fuel injection | inyección | iniezione | injeção, injecção | Einspritzung | injectie, inspuiting | حقن | впрыск | enjeksiyon, püskürtme | wtrysk
pompe à carburant, pompe de gavage, pompe à essence | fuel pump, lift pump | bomba de combustible, bomba de gasolina | pompa carburante, pompa benzina | bomba de combustível, bomba de gasolina | Kraftstoffpumpe, Benzinpumpe, Förderpumpe | brandstofpomp, benzinepomp | طرمبة البنزين, مضخة الوقود, طلمبة | топливный насос, бензонасос | yakıt pompası, benzin pompası | pompa paliwa
pompe haute pression, pompe HP, pompe d'injection | high pressure pump, HP pump, injection pump | bomba de alta presión, bomba inyectora | pompa alta pressione, pompa iniezione | bomba de alta pressão, bomba injetora | Hochdruckpumpe, Einspritzpumpe | hogedrukpomp | مضخة الضغط العالي, طرمبة الديزل | ТНВД, насос высокого давления | yüksek basınç pompası, mazot pompası | pompa wysokiego ciśnienia, pompa wtryskowa
rampe commune, common rail | common rail, fuel rail | common rail, rampa de inyección | common rail, flauto | common rail, rampa | Common Rail, Rail | common rail | كومن ريل | Common Rail, топливная рампа | common rail | common rail, listwa paliwowa
capteur, sonde | sensor, sender | sensor, sonda | sensore, sonda | sensor | Sensor, Geber, Fühler | sensor | حساس, سنسر | датчик | sensör | czujnik
sonde lambda | lambda sensor, O2 sensor, oxygen sensor, lambda probe | sonda lambda, sensor de oxígeno | sonda lambda | sonda lambda, sensor de oxigênio | Lambdasonde | lambdasonde | حساس الاكسجين, حساس اوكسجين | лямбда-зонд, датчик кислорода | oksijen sensörü, lambda sensörü | sonda lambda
débitmètre, débimètre | MAF, mass air flow sensor, air flow meter, MAF sensor | caudalímetro, medidor de flujo de aire | debimetro, flussometro | medidor de fluxo de ar, sensor MAF | Luftmassenmesser, LMM | luchtmassameter | حساس الهواء, حساس كمية الهواء | ДМРВ, расходомер воздуха | hava akış sensörü | przepływomierz
capteur PMH, capteur vilebrequin, capteur régime | crankshaft sensor, crankshaft position sensor, CKP sensor, crank sensor | sensor de cigüeñal, sensor CKP | sensore giri, sensore albero motore | sensor de rotação, sensor do virabrequim, sensor da cambota | Kurbelwellensensor, Drehzahlgeber, Kurbelwellengeber | krukassensor | حساس الكرنك, حساس عمود الكرنك | ДПКВ, датчик коленвала | krank sensörü, krank mili sensörü | czujnik położenia wału, czujnik wału korbowego
capteur arbre à cames, capteur AAC | camshaft sensor, camshaft position sensor, CMP sensor | sensor de árbol de levas, sensor de fase | sensore di fase, sensore albero a camme | sensor de fase, sensor da árvore de cames | Nockenwellensensor, Phasengeber | nokkenassensor | حساس الكامة, حساس عمود الكامات | ДПРВ, датчик распредвала | eksantrik sensörü | czujnik wałka rozrządu
vanne EGR, EGR | EGR valve, EGR | válvula EGR | valvola EGR | válvula EGR | AGR-Ventil, AGR | EGR-klep | بلف EGR, صمام EGR | клапан ЕГР, клапан EGR, ЕГР | EGR valfi | zawór EGR
filtre à particules, FAP | DPF, diesel particulate filter, particulate filter | filtro de partículas, FAP | filtro antiparticolato, FAP | filtro de partículas | Dieselpartikelfilter, DPF, Partikelfilter | roetfilter, roetpartikelfilter | فلتر الجزيئات, DPF | сажевый фильтр, DPF | partikül filtresi, DPF | filtr cząstek stałych, DPF, FAP
régénération | regeneration, regen | regeneración | rigenerazione | regeneração | Regeneration, Regenerierung | regeneratie | حرق الفلتر | регенерация, прожиг | rejenerasyon | regeneracja, wypalanie
turbo, turbocompresseur | turbo, turbocharger | turbo, turbocompresor | turbo, turbocompressore | turbo, turbocompressor | Turbo, Turbolader | turbo | تيربو, تربو | турбина, турбо, турбокомпрессор | turbo | turbo, turbosprężarka
surpression turbo, sous-pression, pression de suralimentation, surpression | overboost, underboost, boost pressure, boost | sobrepresión, subpresión, presión de turbo | sovralimentazione, pressione turbo, overboost | sobrepressão, pressão do turbo | Ladedruck, Überladedruck, Unterladedruck | turbodruk, laaddruk | ضغط التيربو | давление наддува, наддув, передув, недодув | turbo basıncı, aşırı basınç | doładowanie, ciśnienie doładowania
électrovanne | solenoid valve, solenoid | electroválvula, solenoide | elettrovalvola | eletroválvula, solenoide | Magnetventil | magneetklep | صمام كهربائي, سلونويد | электроклапан, соленоид | selenoid valf | elektrozawór
bougie d'allumage, bougies d'allumage, bougie, bougies | spark plug, spark plugs | bujía, bujías | candela, candele | vela de ignição | Zündkerze, Zündkerzen | bougie | بوجي, بواجي, شمعات الاحتراق | свеча зажигания, свечи зажигания | buji | świeca zapłonowa, świece zapłonowe
bougie de préchauffage, bougies de préchauffage, préchauffage | glow plug, glow plugs, preheating | bujía de precalentamiento, calentador, precalentamiento | candeletta, candelette, preriscaldo | vela aquecedora, pré-aquecimento | Glühkerze, Glühkerzen, Vorglühen | gloeibougie, voorgloeien | بوجي التسخين, شمعات التسخين | свеча накала, свечи накала | kızdırma bujisi, ön ısıtma | świeca żarowa, świece żarowe
bobine d'allumage, bobine | ignition coil, coil pack, coil | bobina de encendido, bobina | bobina di accensione, bobina | bobina de ignição, bobina | Zündspule | bobine | كويل, ملف الاشعال | катушка зажигания | ateşleme bobini, bobin | cewka zapłonowa
allumage | ignition | encendido | accensione | ignição | Zündung | ontsteking | اشعال | зажигание | ateşleme | zapłon
raté d'allumage, ratés d'allumage, ratés | misfire, misfiring | fallo de encendido, falla de encendido | mancata accensione, misfire | falha de ignição | Zündaussetzer, Aussetzer | overslaan, misfire | تقطيع | пропуски зажигания, троит | tekleme | wypadanie zapłonów
voyant, témoin | warning light, warning lamp, light on | testigo, luz de advertencia, chivato | spia | luz de advertência, luz espia | Warnleuchte, Kontrollleuchte, Leuchte | waarschuwingslampje, lampje | لمبة, ضوء تحذير | лампа, контрольная лампа, горит | uyarı lambası | kontrolka, lampka
voyant moteur, voyant orange, voyant défaut moteur | check engine light, check engine, engine light, MIL, engine management light | luz de motor, testigo motor, check engine | spia motore, spia avaria motore | luz de injeção, luz do motor, check engine | Motorkontrollleuchte, MKL, Motorleuchte | motorlampje, motorstoringslampje | لمبة المحرك, لمبة الشيك, لمبة الماكينة | лампа check engine, чек, check engine | motor arıza lambası, check engine | kontrolka silnika, check engine
code défaut, codes défaut, code erreur, défaut | fault code, error code, trouble code, DTC | código de avería, código de error, código de falla | codice errore, codice guasto | código de falha, código de erro | Fehlercode, Fehler, Fehlerspeicher | foutcode, storingscode | كود عطل, كود العطل, كود | код ошибки, ошибка | arıza kodu, hata kodu | kod błędu, błąd
effacer les défauts, effacement défauts | clear codes, clear faults, erase codes, clear DTC | borrar códigos, borrar errores | cancellare errori | apagar códigos, apagar erros | Fehler löschen | fouten wissen | مسح الاعطال, مسح الكود | удалить ошибки, сбросить ошибки | arıza silme, hata silme | kasowanie błędów
diagnostic, diag | diagnostic, diagnosis, diagnostics | diagnóstico, diagnosis | diagnosi, diagnostica | diagnóstico | Diagnose | diagnose | فحص, تشخيص, فحص كمبيوتر | диагностика | arıza tespit, teşhis, diagnostik | diagnostyka, diagnoza
valise diagnostic, valise, outil diagnostic, interface diagnostic | scan tool, diagnostic tool, scanner, code reader | máquina de diagnosis, escáner, equipo de diagnosis | strumento diagnosi, tester | scanner, máquina de diagnóstico | Diagnosegerät, Tester | diagnoseapparatuur, uitleesapparaat | جهاز فحص, جهاز تشخيص | сканер, диагностический прибор, адаптер | arıza tespit cihazı | tester, interfejs diagnostyczny
calculateur, calculateur moteur, boîtier moteur | ECU, ECM, engine control unit, engine computer, control unit | centralita, ECU, unidad de control | centralina, ECU | módulo de injeção, ECU, centralina | Steuergerät, Motorsteuergerät, ECU | ECU, motormanagement, regelapparaat | كمبيوتر, كمبيوتر المحرك, وحدة التحكم | ЭБУ, блок управления, ECU | beyin, motor beyni, ECU | sterownik, sterownik silnika, ECU
BSI, boîtier de servitude, UCH | BCM, body control module, BSI, UCH | BSI, BCM, módulo de confort | BSI, body computer | BSI, BCM, módulo de conforto | BSI, BCM, Bordnetzsteuergerät, Komfortsteuergerät | BSI, BCM | BSI, كمبيوتر الهيكل | BSI, БСИ, блок комфорта, BCM | BSI, BCM, gövde kontrol modülü | BSI, BCM, moduł komfortu
calculateur airbag | airbag module, airbag control unit, SRS module, ACU | centralita airbag | centralina airbag | módulo airbag, centralina airbag | Airbagsteuergerät | airbag module | كمبيوتر الايرباج | блок SRS, блок airbag | airbag beyni | sterownik airbag, moduł poduszek
tableau de bord, combiné, combiné d'instruments, compteur | instrument cluster, dashboard, cluster, speedometer | cuadro de instrumentos, cuadro, tablero | quadro strumenti, cruscotto | painel de instrumentos, quadrante | Kombiinstrument, Tacho, Armaturenbrett | dashboard, instrumentenpaneel, tellerklok | طبلون, عداد, لوحة العدادات | приборная панель, щиток приборов, панель приборов | gösterge paneli, kadran | licznik, zegary, deska rozdzielcza
kilométrage, compteur kilométrique | mileage, odometer | kilometraje, cuentakilómetros | chilometraggio, contachilometri | quilometragem, hodômetro, conta-quilómetros | Kilometerstand, Tachostand | kilometerstand | ممشى, عداد المسافات | пробег, одометр | kilometre | przebieg, drogomierz
correction kilométrique, recalibrage compteur | mileage correction, odometer correction, mileage calibration | corrección de kilometraje | correzione chilometraggio | correção de quilometragem | Tachojustierung, Kilometerkorrektur | kilometerstand aanpassen | تعديل العداد | корректировка пробега, коррекция пробега | kilometre düzeltme | korekta licznika
antidémarrage, anti-démarrage, immobiliseur, immo | immobilizer, immobiliser, immo | inmovilizador, immo | immobilizzatore, immobilizer, immo | imobilizador, imobilizer | Wegfahrsperre, WFS, Immo | startonderbreker, immobilizer | ايموبلايزر, مانع التشغيل, امبوليزر | иммобилайзер, иммо | immobilizer | immobilizer, immo
clé, clef, clés | key, keys, car key | llave, llaves | chiave, chiavi | chave, chaves | Schlüssel | sleutel | مفتاح, مفاتيح | ключ, ключи | anahtar | kluczyk, klucz
télécommande, plip | remote, key fob, remote control, fob | mando, mando a distancia, telemando | telecomando | comando, controle remoto | Fernbedienung, Funkschlüssel | afstandsbediening | ريموت | брелок, пульт | kumanda | pilot
transpondeur, puce de clé | transponder, transponder chip | transpondedor, transponder | transponder | transponder, transpônder | Transponder | transponder | ترانسبوندر, شريحة المفتاح | транспондер, чип ключа | transponder | transponder
clés perdues, perte de clé, toutes clés perdues | all keys lost, AKL, lost key, lost keys | pérdida de todas las llaves, llave perdida | chiavi perse | perda de chaves, chave perdida | alle Schlüssel verloren, Schlüssel verloren | alle sleutels kwijt | ضياع المفاتيح, فقدان المفتاح | все ключи утеряны, потеря ключей | tüm anahtarlar kayıp, anahtar kaybı | utrata kluczy, zgubione klucze
double de clé, copie de clé, ajout de clé | spare key, duplicate key, add key, key copy | copia de llave, duplicado de llave | duplicato chiave, copia chiave | cópia de chave, chave reserva | Zweitschlüssel, Schlüssel nachmachen, Schlüssel anlernen | reservesleutel, sleutel bijmaken | نسخ مفتاح, مفتاح احتياطي | дубликат ключа, изготовление ключа | yedek anahtar, anahtar kopyalama | dorobienie kluczyka, kopia kluczyka
démarrage sans clé, keyless, mains libres | keyless, keyless go, keyless entry, smart key, proximity key | llave inteligente, keyless | keyless, chiave elettronica | keyless, chave presencial | Keyless, Keyless Go, Komfortzugang | keyless | مفتاح ذكي, سمارت كي | бесключевой доступ, смарт-ключ | akıllı anahtar | keyless, kluczyk zbliżeniowy
carte mains libres, carte clé | key card, keycard, card key | tarjeta llave | key card, chiave tessera | cartão chave | Schlüsselkarte, Keycard | sleutelkaart | كارت المفتاح | ключ-карта | kart anahtar | karta, karta Renault
neiman, antivol de direction | steering lock, ESL, ELV, steering column lock | bloqueo de dirección, antirrobo | bloccasterzo | trava de direção, bloqueio da direção | Lenkradschloss, Lenkschloss | stuurslot | قفل الدركسون | замок рулевой колонки, блокировка руля | direksiyon kilidi | blokada kierownicy
contacteur à clé, contacteur de démarrage | ignition switch | contacto, llave de contacto | blocchetto accensione | comutador de ignição | Zündschloss, Zündschalter | contactslot | سويتش, مفتاح التشغيل | замок зажигания | kontak | stacyjka
programmation, programmer | programming, program | programación, programar | programmazione, programmare | programação, programar | Programmierung, Programmieren, Anlernen | programmeren | برمجة | программирование, прописать, прописка | programlama | programowanie
codage, coder | coding, adaptation | codificación, codificar | codifica, codificare | codificação, codificar | Codierung, Codieren, Anpassung | coderen, codering | تكويد, ترميز | кодирование | kodlama | kodowanie
adaptation, apprentissage, initialisation | adaptation, learning, relearn, initialization | adaptación, aprendizaje | autoapprendimento, adattamento | adaptação, aprendizagem | Anlernen, Adaption, Grundeinstellung | aanleren, adaptatie | تعليم, تكيف | адаптация, обучение | adaptasyon, öğrenme | adaptacja, przyuczenie
reprogrammation, reprog, cartographie, remap | remap, tuning, chip tuning, chiptuning, ECU tuning, map | reprogramación, chiptuning, mapa | rimappatura, mappa, chiptuning | reprogramação, remap, chiptuning | Chiptuning, Kennfeld, Softwareoptimierung | chiptuning, remap | برمجة الكمبيوتر, ريماب | чип-тюнинг, прошивка, калибровка | chip tuning, yazılım | chiptuning, remap, mapa
mise à jour logicielle, mise à jour | software update, firmware update, update | actualización de software, actualización | aggiornamento software, aggiornamento | atualização de software, atualização | Softwareupdate, Update, Flashen | software-update, update | تحديث السوفت وير, تحديث | обновление ПО, перепрошивка, обновление | yazılım güncellemesi, güncelleme | aktualizacja oprogramowania, aktualizacja
lecture, lire | read, reading | lectura, leer | lettura, leggere | leitura, ler | Auslesen, Lesen | uitlezen, lezen | قراءة | чтение, считать, вычитать | okuma | odczyt
écriture, écrire | write, writing | escritura, escribir | scrittura, scrivere | escrita, gravar, gravação | Schreiben | schrijven | كتابة | запись, записать | yazma | zapis
fichier, dump, sauvegarde | file, dump, backup | archivo, fichero, volcado | file, dump | arquivo, ficheiro, dump | Datei, Dump, Sicherung | bestand, dump | ملف, داتا | файл, дамп | dosya, dump | plik, zrzut, wsad
somme de contrôle, checksum | checksum, CRC | checksum, suma de verificación | checksum | checksum | Checksumme, Prüfsumme | checksum | تشيك سم | контрольная сумма | checksum | suma kontrolna
désactivation, suppression | delete, removal, off, disable | anulación, eliminación, desactivar | eliminazione, disattivazione | anulação, desativação | Deaktivierung, Abschaltung, Entfernung | uitschakelen, verwijderen | الغاء | отключение, удаление | iptal, kapatma | wyłączenie, usunięcie
airbag, coussin gonflable | airbag, SRS, air bag | airbag, bolsa de aire | airbag | airbag, bolsa de ar | Airbag | airbag | ايرباج, ايرباق, وسادة هوائية | подушка безопасности, airbag, SRS | hava yastığı, airbag | poduszka powietrzna, airbag
données de crash, crash data, effacement crash | crash data, crash reset, airbag reset | datos de choque, crash data | crash data, dati crash | dados de colisão, crash data | Crashdaten | crash data | داتا الحادث, مسح الحادث | краш, удаление краша | çarpışma verisi, crash data | dane kolizji, crash data
ABS | ABS, anti-lock braking | ABS | ABS | ABS | ABS | ABS | ABS | АБС, ABS | ABS | ABS
ESP, antipatinage | ESP, ESC, traction control, stability control | ESP, control de tracción | ESP, controllo di trazione | ESP, controle de tração | ESP, ASR | ESP, tractiecontrole | ESP, التحكم بالثبات | ESP, курсовая устойчивость, антипробуксовка | ESP, çekiş kontrol | ESP, kontrola trakcji
frein, freins, freinage | brake, brakes, braking | freno, frenos, frenado | freno, freni, frenata | freio, travão, travões, frenagem | Bremse, Bremsen | rem, remmen | فرامل | тормоз, тормоза | fren, frenler | hamulec, hamulce
frein à main électrique, frein de parking | electric parking brake, EPB, parking brake, handbrake | freno de mano eléctrico, freno de estacionamiento | freno di stazionamento elettrico, freno a mano | travão de mão elétrico, freio de estacionamento | elektrische Parkbremse, Handbremse, EPB | elektrische handrem, parkeerrem | فرامل اليد | электрический стояночный тормоз, ручник | elektrikli el freni, el freni | elektryczny hamulec postojowy, hamulec ręczny
contacteur de stop, contacteur de frein | brake light switch, brake switch, stop light switch | interruptor de freno, interruptor luz de freno | interruttore stop, interruttore freno | interruptor de freio, interruptor de stop | Bremslichtschalter | remlichtschakelaar | سويتش الفرامل | датчик стоп-сигнала, лягушка | fren müşürü, stop müşürü | włącznik świateł stop
direction assistée | power steering, EPS | dirección asistida | servosterzo, idroguida | direção assistida, direção hidráulica | Servolenkung | stuurbekrachtiging | باور ستيرنج, الدركسون | усилитель руля, ГУР, ЭУР | hidrolik direksiyon, elektrikli direksiyon | wspomaganie kierownicy
climatisation, clim | air conditioning, AC, A/C, aircon, climate control | aire acondicionado, climatizador | climatizzatore, aria condizionata, clima | ar condicionado, climatização | Klimaanlage, Klima | airco, airconditioning | مكيف, تكييف | кондиционер, климат-контроль | klima | klimatyzacja, klima
compresseur de clim, compresseur | AC compressor, compressor | compresor | compressore | compressor | Klimakompressor, Kompressor | compressor | كمبروسر | компрессор кондиционера, компрессор | klima kompresörü, kompresör | kompresor klimatyzacji, kompresor
chauffage, pulseur, ventilation habitacle | heater, heating, blower, blower motor, HVAC | calefacción, ventilador habitáculo | riscaldamento, ventola abitacolo | aquecimento, ventilador | Heizung, Gebläse | verwarming, kachel, aanjager | تدفئة, مروحة المكيف | отопитель, печка, вентилятор печки | kalorifer, ısıtma, fan motoru | ogrzewanie, dmuchawa, nawiew
résistance de pulseur, résistance chauffage | blower resistor, blower motor resistor | resistencia del ventilador | resistenza ventola | resistência do ventilador | Gebläsevorwiderstand, Vorwiderstand | aanjagerweerstand | مقاومة المروحة | резистор печки, резистор вентилятора | fan rezistansı | rezystor dmuchawy
faisceau, faisceau électrique, câblage | wiring harness, harness, wiring, loom | cableado, mazo de cables, instalación eléctrica | cablaggio | chicote, cablagem, fiação | Kabelbaum, Verkabelung | kabelboom, bedrading | ضفيرة, شبكة الاسلاك, اسلاك | проводка, жгут проводов | tesisat, kablo demeti | wiązka, instalacja elektryczna
fil, câble | wire, cable | cable, hilo | filo, cavo | fio, cabo | Kabel, Leitung | draad, kabel | سلك, كابل | провод, кабель | kablo | przewód, kabel
masse | ground, earth, ground strap, earth strap | masa, tierra | massa | massa, terra | Masse, Massekabel | massa | ارضي, سلك الارضي | масса | şase | masa
fusible | fuse | fusible | fusibile | fusível | Sicherung | zekering | فيوز, فيوزات | предохранитель | sigorta | bezpiecznik
relais | relay | relé | relè | relé | Relais | relais | ريليه, مرحل | реле | röle | przekaźnik
court-circuit | short circuit | cortocircuito | cortocircuito | curto-circuito | Kurzschluss | kortsluiting | ماس كهربائي, شورت | короткое замыкание | kısa devre | zwarcie
circuit ouvert, coupure de fil | open circuit, broken wire | circuito abierto, cable cortado | circuito aperto, interruzione | circuito aberto, fio partido | Unterbrechung, Leitungsunterbrechung | onderbreking | قطع في السلك | обрыв, обрыв цепи | açık devre, kablo kopukluğu | przerwa w obwodzie
tension | voltage | tensión, voltaje | tensione, voltaggio | tensão, voltagem | Spannung | spanning | فولت, جهد | напряжение | voltaj, gerilim | napięcie
consommation électrique, décharge, courant de fuite | parasitic drain, battery drain, current draw | consumo eléctrico, descarga | assorbimento, dispersione | consumo elétrico, descarga | Ruhestrom, Stromverbrauch | sluipstroom | تفريغ البطارية, سحب كهرباء | утечка тока, разряд | kaçak akım | upływ prądu, pobór prądu
alimentation, plus après contact | power supply, ignition feed, switched live | alimentación | alimentazione | alimentação | Spannungsversorgung, Zündungsplus, Klemme 15 | voeding | تغذية | питание | besleme | zasilanie
résistance | resistance, resistor | resistencia | resistenza | resistência | Widerstand | weerstand | مقاومة | сопротивление, резистор | direnç | rezystancja, rezystor
multimètre | multimeter, voltmeter | multímetro, polímetro | multimetro, tester | multímetro | Multimeter | multimeter | ملتيميتر, افوميتر | мультиметр, тестер | multimetre, avometre | multimetr, miernik
oscilloscope | oscilloscope, scope | osciloscopio | oscilloscopio | osciloscópio | Oszilloskop | oscilloscoop | اوسيلوسكوب | осциллограф | osiloskop | oscyloskop
schéma électrique, schéma | wiring diagram, schematic, circuit diagram | esquema eléctrico, diagrama | schema elettrico | esquema elétrico | Schaltplan, Stromlaufplan | bedradingsschema | مخطط كهربائي | схема, электросхема | elektrik şeması | schemat elektryczny
brochage | pinout, pin out | pinout, patillaje | piedinatura, pinout | pinagem | Pinbelegung, Steckerbelegung | pinbezetting | توزيع الاطراف | распиновка | pin dağılımı | rozkład pinów, pinout
connecteur, prise | connector, plug, socket | conector | connettore | conector, ficha | Stecker | connector, stekker | فيشة, موصل | разъем, фишка | soket, konnektör | złącze, wtyczka
prise OBD, prise diagnostic | OBD port, OBD2 port, diagnostic port, DLC | toma OBD, conector OBD | presa OBD | tomada OBD, conector OBD | OBD-Buchse, Diagnosestecker | OBD-aansluiting | منفذ OBD | разъем OBD, диагностический разъем | OBD soketi | gniazdo OBD
multiplexage, réseau CAN, bus CAN | CAN bus, CAN network | bus CAN, red CAN | bus CAN, rete CAN | rede CAN | CAN-Bus, Datenbus | CAN-bus | خط الكان | шина CAN | CAN hattı | magistrala CAN
pas de communication, communication impossible | no communication, no comms, cannot communicate | sin comunicación, no comunica | nessuna comunicazione, non comunica | sem comunicação, não comunica | keine Kommunikation | geen communicatie | لا يوجد اتصال | нет связи | iletişim yok | brak komunikacji
carte électronique, circuit imprimé | circuit board, PCB | placa electrónica, circuito impreso | scheda elettronica, circuito stampato | placa eletrónica, circuito impresso | Platine, Leiterplatte | printplaat | بوردة, لوحة الكترونية | плата | devre kartı | płytka drukowana
soudure, soudure sèche | solder, soldering, dry joint, cold solder | soldadura | saldatura | solda, soldadura | Lötstelle, löten, kalte Lötstelle | solderen | لحام | пайка, непропай | lehim | lutowanie, zimny lut
condensateur | capacitor | condensador | condensatore | capacitor, condensador | Kondensator | condensator | مكثف | конденсатор | kondansatör | kondensator
transistor | transistor, MOSFET | transistor | transistor | transístor, transistor | Transistor | transistor | ترانزستور | транзистор | transistör | tranzystor
moteur pas à pas | stepper motor | motor paso a paso | motore passo-passo | motor de passo | Schrittmotor | stappenmotor | ماتور خطوي | шаговый двигатель | step motor | silnik krokowy
boîte de vitesses | gearbox, transmission | caja de cambios | cambio, scatola del cambio | caixa de velocidades, caixa de câmbio | Getriebe, Schaltgetriebe | versnellingsbak | علبة السرعة, قير, جير | коробка передач, КПП | şanzıman, vites kutusu | skrzynia biegów
boîte automatique, BVA | automatic transmission, automatic gearbox, TCU | caja automática, cambio automático | cambio automatico | caixa automática, câmbio automático | Automatikgetriebe | automatische versnellingsbak | قير اوتوماتيك | АКПП, коробка автомат | otomatik şanzıman | automatyczna skrzynia biegów
boîte DSG, double embrayage, mécatronique | DSG, dual clutch, DCT, mechatronic, mechatronics | DSG, doble embrague, mecatrónica | DSG, doppia frizione, meccatronica | DSG, dupla embraiagem, mecatrónica | DSG, Doppelkupplung, Mechatronik | DSG, dubbele koppeling | DSG, دبل كلتش | DSG, мехатроник | DSG, çift kavrama | DSG, podwójne sprzęgło, mechatronika
embrayage | clutch | embrague | frizione | embraiagem, embreagem | Kupplung | koppeling | كلتش, دبرياج | сцепление | debriyaj | sprzęgło
volant moteur, volant bimasse | flywheel, dual mass flywheel, DMF | volante motor, volante bimasa | volano, volano bimassa | volante motor, volante bimassa | Schwungrad, Zweimassenschwungrad | vliegwiel | فلايويل, حدافة | маховик, двухмассовый маховик | volan, çift kütleli volan | koło zamachowe, koło dwumasowe, dwumasa
courroie de distribution, distribution | timing belt, cambelt | correa de distribución, distribución | cinghia di distribuzione, distribuzione | correia de distribuição, distribuição | Zahnriemen, Steuerriemen | distributieriem, distributie | سير التايمن | ремень ГРМ, ГРМ | triger kayışı, triger | pasek rozrządu, rozrząd
chaîne de distribution | timing chain | cadena de distribución | catena di distribuzione | corrente de distribuição | Steuerkette | distributieketting | جنزير التايمن, كاتينة | цепь ГРМ | triger zinciri | łańcuch rozrządu
courroie | belt | correa | cinghia | correia | Riemen | riem | سير | ремень | kayış | pasek
courroie accessoire | serpentine belt, auxiliary belt, drive belt, accessory belt | correa auxiliar, correa de accesorios | cinghia servizi | correia auxiliar, correia do alternador | Keilrippenriemen, Antriebsriemen | multiriem, aandrijfriem | سير الدينامو | приводной ремень, ремень генератора | V kayışı, alternatör kayışı | pasek wielorowkowy, pasek osprzętu
joint de culasse | head gasket | junta de culata | guarnizione della testata | junta da cabeça, junta do cabeçote | Zylinderkopfdichtung, ZKD | koppakking | وجه السلندر, جوان راس | прокладка ГБЦ | silindir kapak contası | uszczelka pod głowicą
culasse | cylinder head | culata | testata | cabeça do motor, cabeçote | Zylinderkopf | cilinderkop | راس المكينة, سلندر | ГБЦ, головка блока | silindir kapağı | głowica
surchauffe, chauffe | overheating, overheat, running hot | sobrecalentamiento, se calienta | surriscaldamento | sobreaquecimento | Überhitzung | oververhitting | سخونة, ارتفاع الحرارة | перегрев | hararet, aşırı ısınma | przegrzewanie, przegrzanie
refroidissement, liquide de refroidissement | cooling, coolant, antifreeze | refrigeración, refrigerante, anticongelante | raffreddamento, liquido refrigerante | arrefecimento, líquido de arrefecimento | Kühlung, Kühlmittel, Kühlwasser | koeling, koelvloeistof | تبريد, ماء الرديتر, سائل التبريد | охлаждение, антифриз, охлаждающая жидкость | soğutma, antifriz | chłodzenie, płyn chłodniczy
radiateur | radiator | radiador | radiatore | radiador | Kühler | radiator | رديتر | радиатор | radyatör | chłodnica
ventilateur, motoventilateur, GMV | fan, radiator fan, cooling fan | ventilador, electroventilador | ventola, elettroventola | ventoinha, eletroventilador | Lüfter, Kühlerlüfter | ventilator, koelventilator | مروحة, مراوح | вентилятор | fan, radyatör fanı | wentylator
thermostat, calorstat | thermostat | termostato | termostato | termostato | Thermostat | thermostaat | ثرموستات, بلف الحرارة | термостат | termostat | termostat
sonde de température | temperature sensor, coolant temperature sensor, ECT sensor | sensor de temperatura | sensore temperatura | sensor de temperatura | Temperatursensor, Temperaturfühler | temperatuursensor | حساس الحرارة | датчик температуры | sıcaklık sensörü, hararet müşürü | czujnik temperatury
pompe à eau | water pump | bomba de agua | pompa acqua | bomba de água | Wasserpumpe | waterpomp | طرمبة الماء, مضخة الماء | помпа, водяной насос | devirdaim, su pompası | pompa wody
vase d'expansion | expansion tank, coolant reservoir | vaso de expansión | vaschetta di espansione | vaso de expansão | Ausgleichsbehälter | expansievat | قربة الماء, خزان التمدد | расширительный бачок | genleşme kabı | zbiornik wyrównawczy
huile, vidange | oil, engine oil, oil change | aceite, cambio de aceite | olio, cambio olio | óleo, troca de óleo | Öl, Motoröl, Ölwechsel | olie | زيت, تغيير الزيت | масло, замена масла | yağ, yağ değişimi | olej, wymiana oleju
pression d'huile | oil pressure | presión de aceite | pressione olio | pressão de óleo | Öldruck | oliedruk | ضغط الزيت | давление масла | yağ basıncı | ciśnienie oleju
fuite | leak, leaking | fuga, pérdida | perdita | fuga, vazamento | Leck, Undichtigkeit, undicht | lek, lekkage | تسريب, تهريب | течь, утечка | kaçak, sızıntı | wyciek
consommation | consumption, fuel consumption, mpg | consumo | consumo | consumo | Verbrauch | verbruik | استهلاك, صرفية | расход, расход топлива | tüketim, yakıt tüketimi | spalanie, zużycie paliwa
fumée, fumée noire, fumée blanche, fumée bleue | smoke, black smoke, white smoke, blue smoke | humo, humo negro, humo blanco | fumo, fumo nero, fumo bianco | fumaça, fumo | Rauch, schwarzer Rauch, weißer Rauch | rook, zwarte rook | دخان, دخان اسود, دخان ابيض | дым, черный дым, белый дым | duman, siyah duman, beyaz duman | dym, czarny dym
perte de puissance, manque de puissance | loss of power, lack of power, power loss, low power | pérdida de potencia, falta de potencia | perdita di potenza, mancanza di potenza | perda de potência, falta de potência | Leistungsverlust, keine Leistung, zieht nicht | vermogensverlies | ضعف العزم, ضعف السحب | потеря мощности, не тянет | güç kaybı, çekiş kaybı | spadek mocy, brak mocy
mode dégradé, mode sécurité | limp mode, limp home, safe mode, emergency mode | modo de emergencia, modo seguro | modalità recovery, recovery | modo de emergência, modo de segurança | Notlauf, Notlaufprogramm | noodloop, noodprogramma | وضع الطوارئ, وضع الامان | аварийный режим | emniyet modu, limp modu | tryb awaryjny
ralenti | idle, idling | ralentí | minimo | marcha lenta, ralenti | Leerlauf | stationair | رلانتي, سلانسيه | холостой ход, холостые обороты | rölanti | bieg jałowy, wolne obroty
calage, cale, s'arrête | stalling, stalls, cuts out | se cala, se apaga | si spegne | morre, apaga | geht aus, Motor aus | slaat af, valt uit | يطفي, ينطفي, تطفي | глохнет | stop ediyor | gaśnie
à-coups, trous à l'accélération | jerking, hesitation, stuttering, surging | tirones, falla al acelerar | strattoni, vuoti | solavancos, engasgos | Ruckeln, Stottern | schokken, inhouden | رجة, رعشة | рывки, дергается, провалы | sarsıntı | szarpanie, przerywanie
cliquetis, cognement | knocking, knock, pinging, pinking | picado, golpeteo, cascabeleo | battito in testa, detonazione | batida, detonação | Klopfen | pingelen, kloppen | طرقعة, طقطقة | детонация, стук | vuruntu | stuki, spalanie stukowe
bruit | noise | ruido | rumore | ruído, barulho | Geräusch | geluid, lawaai | صوت, ضجيج | шум | ses, gürültü | hałas
vibration, vibrations | vibration, vibrations, shaking, shudder | vibración, vibraciones | vibrazione, vibrazioni | vibração | Vibration, Vibrationen, Rütteln | trilling, trillingen | اهتزاز, رجفة | вибрация | titreme, titreşim | wibracje, drgania
régime moteur, compte-tours | rpm, revs, rev counter, tachometer | revoluciones, cuentarrevoluciones | giri, contagiri | rotação, conta-rotações | Drehzahl, Drehzahlmesser | toerental, toerenteller | دورات, عداد الدورات | обороты, тахометр | devir, devir saati | obroty, obrotomierz
moteur | engine, motor | motor | motore | motor | Motor | motor | محرك, مكينة, موتور | двигатель, мотор, ДВС | motor | silnik
diesel, gazole, gasoil | diesel | diésel, gasóleo | diesel, gasolio | diesel, gasóleo | Diesel | diesel | ديزل, مازوت, سولار | дизель, солярка | dizel, mazot | diesel, ropa
essence | petrol, gasoline | gasolina | benzina | gasolina | Benzin | benzine | بنزين | бензин | benzin | benzyna
GPL | LPG, autogas | GLP, autogás | GPL | GPL | Autogas, LPG | LPG | غاز | ГБО, газ, пропан | LPG, otogaz | LPG, instalacja gazowa
carburant | fuel | combustible, carburante | carburante | combustível | Kraftstoff, Sprit | brandstof | وقود | топливо | yakıt | paliwo
réservoir | fuel tank, tank | depósito, tanque | serbatoio | depósito, tanque | Tank | tank | خزان | бак, топливный бак | yakıt deposu, depo | zbiornik, bak
jauge à carburant, sonde de niveau | fuel gauge, fuel level sensor, fuel sender | aforador, sensor de nivel | galleggiante, indicatore livello | boia, sensor de nível | Tankgeber, Tankanzeige | tankmeter | عوامة البنزين, مؤشر الوقود | датчик уровня топлива | şamandıra, yakıt göstergesi | czujnik poziomu paliwa, pływak
filtre à gazole, filtre à carburant | fuel filter, diesel filter | filtro de combustible, filtro de gasoil | filtro carburante, filtro gasolio | filtro de combustível | Kraftstofffilter, Dieselfilter | brandstoffilter | فلتر الوقود, فلتر الديزل | топливный фильтр | yakıt filtresi, mazot filtresi | filtr paliwa
filtre à air | air filter | filtro de aire | filtro aria | filtro de ar | Luftfilter | luchtfilter | فلتر الهواء | воздушный фильтр | hava filtresi | filtr powietrza
AdBlue, SCR, urée | AdBlue, DEF, SCR | AdBlue, SCR, urea | AdBlue, SCR | AdBlue, ARLA, SCR | AdBlue, SCR, Harnstoff | AdBlue, SCR | ادبلو | AdBlue, мочевина | AdBlue | AdBlue, SCR
capteur NOx, sonde NOx | NOx sensor | sensor NOx | sensore NOx | sensor NOx | NOx-Sensor | NOx-sensor | حساس NOx | датчик NOx | NOx sensörü | czujnik NOx
catalyseur, pot catalytique | catalytic converter, catalyst | catalizador | catalizzatore, catalitico | catalisador | Katalysator, Kat | katalysator | دبة, كتلايزر | катализатор | katalitik konvertör, katalizör | katalizator
échappement | exhaust | escape | scarico | escape | Auspuff, Abgas | uitlaat | شكمان, عادم | выхлоп, глушитель | egzoz | wydech, układ wydechowy
admission | intake, inlet, intake manifold | admisión | aspirazione | admissão | Ansaugung, Ansaugkrümmer | inlaat | سحب الهواء, منفولد السحب | впуск, впускной коллектор | emme, emme manifoldu | dolot, kolektor ssący
boîtier papillon, papillon | throttle body, throttle | mariposa, cuerpo de aceleración | corpo farfallato, farfalla | corpo de borboleta, borboleta | Drosselklappe | gasklephuis, gasklep | بوابة الهواء, ثروتل | дроссельная заслонка, дроссель | gaz kelebeği | przepustnica
pédale d'accélérateur | accelerator pedal, gas pedal, throttle pedal | pedal del acelerador | pedale acceleratore | pedal do acelerador | Gaspedal, Fahrpedal | gaspedaal | دواسة البنزين | педаль газа | gaz pedalı | pedał gazu
soupape, soupapes | valve, valves | válvula, válvulas | valvola, valvole | válvula, válvulas | Ventil, Ventile | klep, kleppen | صباب, صمام | клапан, клапаны | supap | zawór, zawory
compression | compression | compresión | compressione | compressão | Kompression | compressie | كومبريسن | компрессия | kompresyon | kompresja
pression | pressure | presión | pressione | pressão | Druck | druk | ضغط | давление | basınç | ciśnienie
régulateur de pression, capteur pression rail | pressure regulator, rail pressure sensor, fuel pressure regulator | regulador de presión, sensor de presión de rail | regolatore di pressione, sensore pressione rail | regulador de pressão | Druckregelventil, Raildrucksensor, Druckregler | drukregelaar | منظم الضغط, حساس ضغط الديزل | регулятор давления, датчик давления топлива | basınç regülatörü, rail basınç sensörü | regulator ciśnienia, czujnik ciśnienia paliwa
démarrage à froid | cold start | arranque en frío | avviamento a freddo | arranque a frio, partida a frio | Kaltstart | koude start | تشغيل على البارد | холодный запуск | soğuk çalıştırma | zimny rozruch
démarrage à chaud | hot start, warm start | arranque en caliente | avviamento a caldo | arranque a quente | Warmstart | warme start | تشغيل على الساخن | горячий запуск | sıcak çalıştırma | ciepły rozruch
stop and start, start and stop | start stop, start-stop | start stop | start stop | start stop | Start-Stopp | start-stop | ستارت ستوب | старт-стоп | start stop | start-stop
hybride | hybrid | híbrido | ibrido | híbrido | Hybrid | hybride | هايبرد, هجين | гибрид | hibrit | hybryda
véhicule électrique, voiture électrique | electric vehicle, EV, electric car | vehículo eléctrico, coche eléctrico | auto elettrica, veicolo elettrico | carro elétrico, veículo elétrico | Elektroauto, Elektrofahrzeug | elektrische auto | سيارة كهربائية | электромобиль | elektrikli araç | samochód elektryczny
batterie haute tension, batterie de traction | high voltage battery, HV battery, traction battery | batería de alta tensión | batteria alta tensione | bateria de alta tensão | Hochvoltbatterie, HV-Batterie | hoogvoltbatterij | بطارية الجهد العالي | высоковольтная батарея | yüksek voltaj aküsü | akumulator wysokonapięciowy
chargeur, borne de recharge | charger, charging station, onboard charger | cargador, punto de carga | caricatore, colonnina | carregador, posto de carregamento | Ladegerät, Ladestation, Wallbox | lader, laadpaal | شاحن | зарядное устройство | şarj cihazı, şarj istasyonu | ładowarka, stacja ładowania
phare, phares | headlight, headlights, headlamp | faro, faros | faro, fari | farol, faróis | Scheinwerfer | koplamp | فانوس, كشاف | фара, фары | far | reflektor
éclairage, feux | lights, lighting | luces, iluminación | luci, illuminazione | luzes, iluminação | Beleuchtung, Licht | verlichting | اضاءة, انوار | освещение, фонари | aydınlatma | oświetlenie, światła
ampoule | bulb | bombilla, lámpara | lampadina | lâmpada | Glühbirne, Birne | lamp | لمبة | лампа, лампочка | ampul | żarówka
lève-vitre, lève-vitres, vitre électrique | window regulator, power window, window motor | elevalunas, alzacristales | alzacristalli, alzavetro | elevador de vidro, vidro elétrico | Fensterheber | raammotor | زجاج كهربائي, ماتور الزجاج | стеклоподъемник | cam krikosu, cam motoru | podnośnik szyby
verrouillage centralisé, condamnation centralisée | central locking | cierre centralizado | chiusura centralizzata | fecho centralizado, trava elétrica | Zentralverriegelung, ZV | centrale vergrendeling | قفل مركزي, سنتر لوك | центральный замок | merkezi kilit | centralny zamek
serrure, barillet | door lock, lock cylinder | cerradura, bombín | serratura, blocchetto | fechadura, canhão | Schloss, Schließzylinder | slot | قفل, كالون | замок, личинка | kilit | zamek, wkładka
rétroviseur | mirror, wing mirror, side mirror | retrovisor, espejo | specchietto, retrovisore | retrovisor, espelho | Spiegel, Außenspiegel | spiegel, buitenspiegel | مراية, مرآة | зеркало | ayna, dikiz aynası | lusterko
essuie-glace, essuie-glaces | wiper, wipers, windscreen wiper | limpiaparabrisas, escobillas | tergicristallo | limpa-vidros, limpador de para-brisa | Scheibenwischer, Wischer | ruitenwisser | مساحات | дворники, стеклоочиститель | silecek | wycieraczki
capteur de pluie | rain sensor | sensor de lluvia | sensore pioggia | sensor de chuva | Regensensor | regensensor | حساس المطر | датчик дождя | yağmur sensörü | czujnik deszczu
autoradio, poste radio | radio, head unit, stereo, car radio | radio, autorradio | autoradio, radio | rádio, auto-rádio | Radio, Autoradio | autoradio | مسجل, راديو | магнитола | teyp, radyo | radio
code radio, code autoradio | radio code, security code | código radio | codice radio | código do rádio | Radiocode | radiocode | كود الراديو | код магнитолы | radyo kodu | kod radia
GPS, navigation | navigation, GPS, satnav, sat nav | navegador, navegación | navigatore, navigazione | navegação, GPS | Navigation, Navi | navigatie | ملاحة, GPS | навигация | navigasyon | nawigacja
écran | screen, display | pantalla | schermo, display | ecrã, tela | Display, Bildschirm | scherm | شاشة | экран, дисплей | ekran | ekran, wyświetlacz
caméra de recul | reverse camera, rear camera, backup camera | cámara de marcha atrás | telecamera posteriore | câmara de marcha atrás, câmera de ré | Rückfahrkamera | achteruitrijcamera | كاميرا خلفية | камера заднего вида | geri görüş kamerası | kamera cofania
radar de recul, capteur de stationnement | parking sensor, parking sensors, PDC | sensor de aparcamiento | sensori di parcheggio | sensor de estacionamento | Parksensor, Einparkhilfe, PDC | parkeersensor | حساسات الركن | парктроник, датчик парковки | park sensörü | czujniki parkowania
régulateur de vitesse | cruise control | control de crucero, regulador de velocidad | cruise control, regolatore di velocità | cruise control, piloto automático | Tempomat, GRA | cruise control | مثبت السرعة | круиз-контроль | hız sabitleyici | tempomat
pneu, pneus, pression des pneus | tire, tyre, tires, tyres, TPMS, tire pressure | neumático, neumáticos | pneumatico, gomme | pneu, pneus | Reifen, Reifendruck, RDKS | band, banden, bandenspanning | اطار, كفرات, ضغط الاطارات | шины, давление в шинах | lastik, lastik basıncı | opona, ciśnienie w oponach
suspension, amortisseur, amortisseurs | suspension, shock absorber, shock absorbers, strut | suspensión, amortiguador | sospensione, ammortizzatore | suspensão, amortecedor | Fahrwerk, Stoßdämpfer, Federung | vering, schokdemper | مساعدات, نظام التعليق | подвеска, амортизатор | süspansiyon, amortisör | zawieszenie, amortyzator
carrosserie | body, bodywork | carrocería | carrozzeria | carroçaria, lataria | Karosserie | carrosserie | هيكل, بودي | кузов | kaporta | karoseria, nadwozie
rouille, corrosion, oxydation | rust, corrosion | óxido, corrosión | ruggine, corrosione | ferrugem, corrosão | Rost, Korrosion | roest, corrosie | صدأ | ржавчина, коррозия | pas, korozyon | rdza, korozja
humidité, infiltration d'eau | moisture, water ingress, damp | humedad, entrada de agua | umidità, infiltrazione | humidade, infiltração | Feuchtigkeit, Wassereintritt | vocht | رطوبة | влага | nem, su girmesi | wilgoć
remplacement, changer, changement | replacement, replace, swap | sustitución, cambio, cambiar | sostituzione, sostituire | substituição, troca, trocar | Austausch, Wechsel, tauschen | vervanging, vervangen | تغيير, استبدال | замена | değişim, değiştirme | wymiana
démontage, dépose | removal, disassembly | desmontaje | smontaggio | desmontagem | Ausbau | demontage | فك | снятие | sökme | demontaż
réparation, réparer | repair, fix | reparación, reparar | riparazione, riparare | reparação, conserto, reparar | Reparatur, reparieren | reparatie, repareren | تصليح, اصلاح | ремонт | tamir, onarım | naprawa
"""


def _parse():
    concepts = []
    for line in _RAW.strip().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        cols = [c.strip() for c in line.split("|")]
        terms = {}
        for lang, col in zip(LANG_ORDER, cols):
            vals = [v.strip() for v in col.split(",") if v.strip()]
            if vals:
                terms[lang] = vals
        concepts.append(terms)
    return concepts


CONCEPTS = _parse()


class _Index:
    def __init__(self):
        self.exact = {}      # forme indexée -> {concept}
        self.stems = {}      # (langue, racine) -> {concept}
        self.phrases = []    # (forme indexée multi-mots, concept), plus longues d'abord
        for ci, c in enumerate(CONCEPTS):
            for lang, vals in c.items():
                for v in vals:
                    f = " ".join(WORD_RE.findall(index_text(v)))
                    if not f:
                        continue
                    self.exact.setdefault(f, set()).add(ci)
                    toks = f.split()
                    if len(toks) > 1:
                        self.phrases.append((f, ci))
                    else:
                        s = stem(f, lang)
                        if len(s) >= 4:
                            self.stems.setdefault((lang, s), set()).add(ci)
        self.phrases.sort(key=lambda x: -len(x[0]))
        self.phrase_rx = [(re.compile(r"(?<![^\W_])" + re.escape(p).replace(r"\ ", r"[\W_]+") + r"(?![^\W_])"), ci)
                          for p, ci in self.phrases]


_IDX = None


def _index():
    global _IDX
    if _IDX is None:
        _IDX = _Index()
    return _IDX


@lru_cache(maxsize=2048)
def lookup_word(word, lang="fr"):
    """Concepts associés à un mot (déjà replié). Correspondance exacte, puis par racine
    dans la langue de la requête, le français et l'anglais."""
    idx = _index()
    w = index_text(word)
    found = set(idx.exact.get(w, ()))
    if found:
        return tuple(sorted(found))
    if len(w) < 4 or is_stopword(w):
        return ()
    if re.search("[а-яё]", w):
        langs = ["ru"]
    elif re.search("[ء-ي]", w):
        langs = ["ar"]
    else:
        langs = list(dict.fromkeys([lang or "fr", "fr", "en"] + LANG_ORDER))
    for lg in langs:
        if found:
            break
        s = stem(w, lg)
        if len(s) < 4:
            continue
        found |= idx.stems.get((lg, s), set())
        if not found:
            # racine plus courte que celle du glossaire (« démarr » / « démarrag »)
            for (l2, s2), cs in idx.stems.items():
                if l2 == lg and len(s2) > len(s) and s2.startswith(s) and len(s) / len(s2) >= 0.7:
                    found |= cs
    return tuple(sorted(found))


def find_phrases(folded_query):
    """Expressions multi-mots du glossaire présentes dans la requête : [(début, fin, concept)]."""
    out = []
    taken = [False] * len(folded_query)
    for rx, ci in _index().phrase_rx:
        for m in rx.finditer(folded_query):
            if any(taken[m.start():m.end()]):
                continue
            for i in range(m.start(), m.end()):
                taken[i] = True
            out.append((m.start(), m.end(), ci))
    return out


def concept_terms(ci):
    """Liste de (terme, langue) d'un concept."""
    return [(v, lang) for lang, vals in CONCEPTS[ci].items() for v in vals]


def concept_label(ci):
    c = CONCEPTS[ci]
    return (c.get("fr") or c.get("en") or [next(iter(c.values()))[0]])[0]
