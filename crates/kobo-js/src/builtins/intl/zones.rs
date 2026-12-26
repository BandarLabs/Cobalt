//! The time zones of the world by name, and the rule each goes by now.
//!
//! What a zone did in earlier years takes a megabyte to tell and is left to
//! the host. The rule for this year and the next takes a few bytes, and is
//! what nearly every page wants to know.

/// A rule as a POSIX `TZ` setting, and the zones that follow it. A word that
/// ends in `/` stands before all names up to the next one; a star marks a
/// second name of a zone.
#[rustfmt::skip]
pub const RULES: &[(&str, &str)] = &[
    (
        "GMT0",
        "GMT* GMT+0* GMT-0* GMT0* Greenwich* Iceland* Africa/ Abidjan Accra Bamako Banjul \
         Bissau Conakry Dakar Freetown Lome Monrovia Nouakchott Ouagadougou Sao_Tome \
         Timbuktu* America/ Danmarkshavn Atlantic/ Reykjavik St_Helena Etc/ GMT* GMT+0* \
         GMT-0* GMT0* Greenwich*",
    ),
    (
        "EAT-3",
        "Africa/ Addis_Ababa Asmara Asmera* Dar_es_Salaam Djibouti Kampala Mogadishu Nairobi \
         Indian/ Antananarivo Comoro Mayotte",
    ),
    (
        "CET-1",
        "Africa/ Algiers Tunis",
    ),
    (
        "WAT-1",
        "Africa/ Bangui Brazzaville Douala Kinshasa Lagos Libreville Luanda Malabo Ndjamena \
         Niamey Porto-Novo",
    ),
    (
        "CAT-2",
        "Africa/ Blantyre Bujumbura Gaborone Harare Juba Khartoum Kigali Lubumbashi Lusaka \
         Maputo Windhoek",
    ),
    (
        "EET-2EEST,M4.5.5/0,M10.5.4/24",
        "Egypt* Africa/ Cairo",
    ),
    (
        "<+00>0",
        "Africa/ Casablanca El_Aaiun",
    ),
    (
        "CET-1CEST,M3.5.0,M10.5.0/3",
        "CET* MET* Poland* Africa/ Ceuta Arctic/ Longyearbyen Atlantic/ Jan_Mayen* Europe/ \
         Amsterdam Andorra Belgrade Berlin Bratislava Brussels Budapest Busingen Copenhagen \
         Gibraltar Ljubljana Luxembourg Madrid Malta Monaco Oslo Paris Podgorica Prague Rome \
         San_Marino Sarajevo Skopje Stockholm Tirane Vaduz Vatican Vienna Warsaw Zagreb \
         Zurich",
    ),
    (
        "SAST-2",
        "Africa/ Johannesburg Maseru Mbabane",
    ),
    (
        "EET-2",
        "Libya* Africa/ Tripoli Europe/ Kaliningrad",
    ),
    (
        "HST10HDT,M3.2.0,M11.1.0",
        "America/ Adak Atka* US/ Aleutian*",
    ),
    (
        "AKST9AKDT,M3.2.0,M11.1.0",
        "America/ Anchorage Juneau Metlakatla Nome Sitka Yakutat US/ Alaska*",
    ),
    (
        "AST4",
        "America/ Anguilla Antigua Aruba Barbados Blanc-Sablon Curacao Dominica Grenada \
         Guadeloupe Kralendijk Lower_Princes Marigot Martinique Montserrat Port_of_Spain \
         Puerto_Rico Santo_Domingo St_Barthelemy St_Kitts St_Lucia St_Thomas St_Vincent \
         Tortola Virgin*",
    ),
    (
        "<-03>3",
        "America/ Araguaina Asuncion Bahia Belem Buenos_Aires* Catamarca* Cayenne Cordoba* \
         Coyhaique Fortaleza Jujuy* Maceio Mendoza* Montevideo Paramaribo Punta_Arenas Recife \
         Rosario* Santarem Sao_Paulo America/Argentina/ Buenos_Aires Catamarca \
         ComodRivadavia* Cordoba Jujuy La_Rioja Mendoza Rio_Gallegos Salta San_Juan San_Luis \
         Tucuman Ushuaia Antarctica/ Palmer Rothera Atlantic/ Stanley Brazil/ East* Etc/ \
         GMT+3",
    ),
    (
        "EST5",
        "EST* Jamaica* America/ Atikokan Cancun Cayman Coral_Harbour* Jamaica Panama \
         Rainy_River* Winnipeg Canada/ Central*",
    ),
    (
        "CST6",
        "America/ Bahia_Banderas Belize Chihuahua Costa_Rica Edmonton El_Salvador Guatemala \
         Inuvik Managua Merida Mexico_City Monterrey Regina Swift_Current Tegucigalpa \
         Yellowknife* Canada/ Mountain* Saskatchewan* Mexico/ General*",
    ),
    (
        "<-04>4",
        "America/ Boa_Vista Campo_Grande Caracas Cuiaba Guyana La_Paz Manaus Porto_Velho \
         Brazil/ West* Etc/ GMT+4",
    ),
    (
        "<-05>5",
        "America/ Bogota Eirunepe Guayaquil Lima Porto_Acre* Rio_Branco Brazil/ Acre* Etc/ \
         GMT+5",
    ),
    (
        "MST7MDT,M3.2.0,M11.1.0",
        "MST7MDT* Navajo* America/ Boise Cambridge_Bay Ciudad_Juarez Denver Shiprock* US/ \
         Mountain*",
    ),
    (
        "CST6CDT,M3.2.0,M11.1.0",
        "CST6CDT* America/ Chicago Knox_IN* Matamoros Menominee Ojinaga Rankin_Inlet Resolute \
         America/Indiana/ Knox Tell_City America/North_Dakota/ Beulah Center New_Salem US/ \
         Central* Indiana-Starke*",
    ),
    (
        "MST7",
        "MST* America/ Creston Dawson Dawson_Creek Fort_Nelson Hermosillo Mazatlan Phoenix \
         Vancouver Whitehorse Canada/ Pacific* Yukon* Mexico/ BajaSur* US/ Arizona*",
    ),
    (
        "EST5EDT,M3.2.0,M11.1.0",
        "EST5EDT* America/ Detroit Fort_Wayne* Grand_Turk Indianapolis* Iqaluit Louisville* \
         Montreal* Nassau New_York Nipigon* Pangnirtung* Port-au-Prince Thunder_Bay* Toronto \
         America/Indiana/ Indianapolis Marengo Petersburg Vevay Vincennes Winamac \
         America/Kentucky/ Louisville Monticello Canada/ Eastern* US/ East-Indiana* Eastern* \
         Michigan*",
    ),
    (
        "PST8PDT,M3.2.0,M11.1.0",
        "PST8PDT* America/ Ensenada* Los_Angeles Santa_Isabel* Tijuana Mexico/ BajaNorte* US/ \
         Pacific*",
    ),
    (
        "AST4ADT,M3.2.0,M11.1.0",
        "America/ Glace_Bay Goose_Bay Halifax Moncton Thule Atlantic/ Bermuda Canada/ \
         Atlantic*",
    ),
    (
        "<-02>2<-01>,M3.5.0/-1,M10.5.0/0",
        "America/ Godthab* Nuuk Scoresbysund",
    ),
    (
        "CST5CDT,M3.2.0/0,M11.1.0/1",
        "Cuba* America/ Havana",
    ),
    (
        "<-03>3<-02>,M3.2.0,M11.1.0",
        "America/ Miquelon",
    ),
    (
        "<-02>2",
        "America/ Noronha Atlantic/ South_Georgia Brazil/ DeNoronha* Etc/ GMT+2",
    ),
    (
        "<-04>4<-03>,M9.1.6/24,M4.1.6/24",
        "America/ Santiago Chile/ Continental*",
    ),
    (
        "NST3:30NDT,M3.2.0,M11.1.0",
        "America/ St_Johns Canada/ Newfoundland*",
    ),
    (
        "<+08>-8",
        "Singapore* Antarctica/ Casey Asia/ Brunei Choibalsan* Irkutsk Kuala_Lumpur Kuching \
         Singapore Ulaanbaatar Ulan_Bator* Etc/ GMT-8",
    ),
    (
        "<+07>-7",
        "Antarctica/ Davis Asia/ Bangkok Barnaul Ho_Chi_Minh Hovd Krasnoyarsk Novokuznetsk \
         Novosibirsk Phnom_Penh Saigon* Tomsk Vientiane Etc/ GMT-7 Indian/ Christmas",
    ),
    (
        "<+10>-10",
        "Antarctica/ DumontDUrville Asia/ Ust-Nera Vladivostok Etc/ GMT-10 Pacific/ Chuuk \
         Port_Moresby Truk* Yap*",
    ),
    (
        "AEST-10AEDT,M10.1.0,M4.1.0/3",
        "Antarctica/ Macquarie Australia/ ACT* Canberra* Currie* Hobart Melbourne NSW* Sydney \
         Tasmania* Victoria*",
    ),
    (
        "<+05>-5",
        "Antarctica/ Mawson Vostok Asia/ Almaty Aqtau Aqtobe Ashgabat Ashkhabad* Atyrau \
         Dushanbe Oral Qostanay Qyzylorda Samarkand Tashkent Yekaterinburg Etc/ GMT-5 Indian/ \
         Kerguelen Maldives",
    ),
    (
        "NZST-12NZDT,M9.5.0,M4.1.0/3",
        "NZ* Antarctica/ McMurdo South_Pole* Pacific/ Auckland",
    ),
    (
        "<+03>-3",
        "Turkey* Antarctica/ Syowa Asia/ Aden Amman Baghdad Bahrain Damascus Istanbul* Kuwait \
         Qatar Riyadh Etc/ GMT-3 Europe/ Istanbul Minsk",
    ),
    (
        "<+00>0<+02>-2,M3.5.0/1,M10.5.0/3",
        "Antarctica/ Troll",
    ),
    (
        "<+12>-12",
        "Kwajalein* Asia/ Anadyr Kamchatka Etc/ GMT-12 Pacific/ Fiji Funafuti Kwajalein \
         Majuro Nauru Tarawa Wake Wallis",
    ),
    (
        "<+04>-4",
        "Asia/ Baku Dubai Muscat Tbilisi Yerevan Etc/ GMT-4 Europe/ Astrakhan Samara Saratov \
         Ulyanovsk Indian/ Mahe Mauritius Reunion",
    ),
    (
        "EET-2EEST,M3.5.0/0,M10.5.0/0",
        "Asia/ Beirut",
    ),
    (
        "<+06>-6",
        "Asia/ Bishkek Dacca* Dhaka Kashgar* Omsk Thimbu* Thimphu Urumqi Etc/ GMT-6 Indian/ \
         Chagos",
    ),
    (
        "IST-5:30",
        "Asia/ Calcutta* Kolkata",
    ),
    (
        "<+09>-9",
        "Asia/ Chita Dili Khandyga Yakutsk Etc/ GMT-9 Pacific/ Palau",
    ),
    (
        "CST-8",
        "PRC* ROC* Asia/ Chongqing* Chungking* Harbin* Macao* Macau Shanghai Taipei",
    ),
    (
        "<+0530>-5:30",
        "Asia/ Colombo",
    ),
    (
        "EET-2EEST,M3.5.0/3,M10.5.0/4",
        "EET* Asia/ Famagusta Nicosia Europe/ Athens Bucharest Chisinau Helsinki Kiev* Kyiv \
         Mariehamn Nicosia* Riga Sofia Tallinn Tiraspol* Uzhgorod* Vilnius Zaporozhye*",
    ),
    (
        "EET-2EEST,M3.4.4/50,M10.4.4/50",
        "Asia/ Gaza Hebron",
    ),
    (
        "HKT-8",
        "Hongkong* Asia/ Hong_Kong",
    ),
    (
        "WIB-7",
        "Asia/ Jakarta Pontianak",
    ),
    (
        "WIT-9",
        "Asia/ Jayapura",
    ),
    (
        "IST-2IDT,M3.4.4/26,M10.5.0",
        "Israel* Asia/ Jerusalem Tel_Aviv*",
    ),
    (
        "<+0430>-4:30",
        "Asia/ Kabul",
    ),
    (
        "PKT-5",
        "Asia/ Karachi",
    ),
    (
        "<+0545>-5:45",
        "Asia/ Kathmandu Katmandu*",
    ),
    (
        "<+11>-11",
        "Asia/ Magadan Sakhalin Srednekolymsk Etc/ GMT-11 Pacific/ Bougainville Efate \
         Guadalcanal Kosrae Noumea Pohnpei Ponape*",
    ),
    (
        "WITA-8",
        "Asia/ Makassar Ujung_Pandang*",
    ),
    (
        "PST-8",
        "Asia/ Manila",
    ),
    (
        "KST-9",
        "ROK* Asia/ Pyongyang Seoul",
    ),
    (
        "<+0630>-6:30",
        "Asia/ Rangoon* Yangon Indian/ Cocos",
    ),
    (
        "<+0330>-3:30",
        "Iran* Asia/ Tehran",
    ),
    (
        "JST-9",
        "Japan* Asia/ Tokyo",
    ),
    (
        "<-01>1<+00>,M3.5.0/0,M10.5.0/1",
        "Atlantic/ Azores",
    ),
    (
        "WET0WEST,M3.5.0/1,M10.5.0",
        "Portugal* WET* Atlantic/ Canary Faeroe* Faroe Madeira Europe/ Lisbon",
    ),
    (
        "<-01>1",
        "Atlantic/ Cape_Verde Etc/ GMT+1",
    ),
    (
        "ACST-9:30ACDT,M10.1.0,M4.1.0/3",
        "Australia/ Adelaide Broken_Hill South* Yancowinna*",
    ),
    (
        "AEST-10",
        "Australia/ Brisbane Lindeman Queensland*",
    ),
    (
        "ACST-9:30",
        "Australia/ Darwin North*",
    ),
    (
        "<+0845>-8:45",
        "Australia/ Eucla",
    ),
    (
        "<+1030>-10:30<+11>-11,M10.1.0,M4.1.0",
        "Australia/ LHI* Lord_Howe",
    ),
    (
        "AWST-8",
        "Australia/ Perth West*",
    ),
    (
        "<-06>6<-05>,M9.1.6/22,M4.1.6/22",
        "Chile/ EasterIsland* Pacific/ Easter",
    ),
    (
        "GMT0IST,M3.5.0/1,M10.5.0",
        "Eire* Europe/ Dublin",
    ),
    (
        "<-10>10",
        "Etc/ GMT+10 Pacific/ Rarotonga Tahiti",
    ),
    (
        "<-11>11",
        "Etc/ GMT+11 Pacific/ Niue",
    ),
    (
        "<-12>12",
        "Etc/ GMT+12",
    ),
    (
        "<-06>6",
        "Etc/ GMT+6 Pacific/ Galapagos",
    ),
    (
        "<-07>7",
        "Etc/ GMT+7",
    ),
    (
        "<-08>8",
        "Etc/ GMT+8 Pacific/ Pitcairn",
    ),
    (
        "<-09>9",
        "Etc/ GMT+9 Pacific/ Gambier",
    ),
    (
        "<+01>-1",
        "Etc/ GMT-1",
    ),
    (
        "<+13>-13",
        "Etc/ GMT-13 Pacific/ Apia Enderbury* Fakaofo Kanton Tongatapu",
    ),
    (
        "<+14>-14",
        "Etc/ GMT-14 Pacific/ Kiritimati",
    ),
    (
        "<+02>-2",
        "Etc/ GMT-2",
    ),
    (
        "UTC0",
        "UCT* UTC Universal* Zulu* Etc/ UCT* UTC* Universal* Zulu*",
    ),
    (
        "GMT0BST,M3.5.0/1,M10.5.0",
        "GB* GB-Eire* Europe/ Belfast* Guernsey Isle_of_Man Jersey London",
    ),
    (
        "MSK-3",
        "W-SU* Europe/ Kirov Moscow Simferopol Volgograd",
    ),
    (
        "HST10",
        "HST* Pacific/ Honolulu Johnston* US/ Hawaii*",
    ),
    (
        "<+1245>-12:45<+1345>,M9.5.0/2:45,M4.1.0/3:45",
        "NZ-CHAT* Pacific/ Chatham",
    ),
    (
        "ChST-10",
        "Pacific/ Guam Saipan",
    ),
    (
        "<-0930>9:30",
        "Pacific/ Marquesas",
    ),
    (
        "SST11",
        "Pacific/ Midway Pago_Pago Samoa* US/ Samoa*",
    ),
    (
        "<+11>-11<+12>,M10.1.0,M4.1.0/3",
        "Pacific/ Norfolk",
    ),
];

/// Second names of zones, each group behind the first name.
#[rustfmt::skip]
pub const LINKS: &str = "\
    Africa/Asmara Africa/Asmera|Africa/Bamako Africa/Timbuktu|Africa/Cairo Egypt|Africa/Tripoli \
    Libya|America/Adak America/Atka US/Aleutian|America/Anchorage \
    US/Alaska|America/Argentina/Buenos_Aires America/Buenos_Aires|America/Argentina/Catamarca \
    America/Argentina/ComodRivadavia America/Catamarca|America/Argentina/Cordoba \
    America/Cordoba America/Rosario|America/Argentina/Jujuy \
    America/Jujuy|America/Argentina/Mendoza America/Mendoza|America/Atikokan \
    America/Coral_Harbour|America/Chicago US/Central|America/Denver America/Shiprock Navajo \
    US/Mountain|America/Detroit US/Michigan|America/Edmonton America/Yellowknife \
    Canada/Mountain|America/Halifax Canada/Atlantic|America/Havana \
    Cuba|America/Indiana/Indianapolis America/Fort_Wayne America/Indianapolis \
    US/East-Indiana|America/Indiana/Knox America/Knox_IN US/Indiana-Starke|America/Iqaluit \
    America/Pangnirtung|America/Jamaica Jamaica|America/Kentucky/Louisville \
    America/Louisville|America/Los_Angeles US/Pacific|America/Manaus \
    Brazil/West|America/Mazatlan Mexico/BajaSur|America/Mexico_City \
    Mexico/General|America/New_York US/Eastern|America/Noronha Brazil/DeNoronha|America/Nuuk \
    America/Godthab|America/Panama EST|America/Phoenix MST US/Arizona|America/Regina \
    Canada/Saskatchewan|America/Rio_Branco America/Porto_Acre Brazil/Acre|America/Santiago \
    Chile/Continental|America/Sao_Paulo Brazil/East|America/St_Johns \
    Canada/Newfoundland|America/St_Thomas America/Virgin|America/Tijuana America/Ensenada \
    America/Santa_Isabel Mexico/BajaNorte|America/Toronto America/Montreal America/Nipigon \
    America/Thunder_Bay Canada/Eastern|America/Vancouver Canada/Pacific|America/Whitehorse \
    Canada/Yukon|America/Winnipeg America/Rainy_River Canada/Central|Antarctica/McMurdo \
    Antarctica/South_Pole|Arctic/Longyearbyen Atlantic/Jan_Mayen|Asia/Ashgabat \
    Asia/Ashkhabad|Asia/Dhaka Asia/Dacca|Asia/Ho_Chi_Minh Asia/Saigon|Asia/Hong_Kong \
    Hongkong|Asia/Jerusalem Asia/Tel_Aviv Israel|Asia/Kathmandu Asia/Katmandu|Asia/Kolkata \
    Asia/Calcutta|Asia/Macau Asia/Macao|Asia/Makassar Asia/Ujung_Pandang|Asia/Nicosia \
    Europe/Nicosia|Asia/Seoul ROK|Asia/Shanghai Asia/Chongqing Asia/Chungking Asia/Harbin \
    PRC|Asia/Singapore Singapore|Asia/Taipei ROC|Asia/Tehran Iran|Asia/Thimphu \
    Asia/Thimbu|Asia/Tokyo Japan|Asia/Ulaanbaatar Asia/Choibalsan Asia/Ulan_Bator|Asia/Urumqi \
    Asia/Kashgar|Asia/Yangon Asia/Rangoon|Atlantic/Faroe Atlantic/Faeroe|Atlantic/Reykjavik \
    Iceland|Australia/Adelaide Australia/South|Australia/Brisbane \
    Australia/Queensland|Australia/Broken_Hill Australia/Yancowinna|Australia/Darwin \
    Australia/North|Australia/Hobart Australia/Currie Australia/Tasmania|Australia/Lord_Howe \
    Australia/LHI|Australia/Melbourne Australia/Victoria|Australia/Perth \
    Australia/West|Australia/Sydney Australia/ACT Australia/Canberra \
    Australia/NSW|Europe/Athens EET|Europe/Brussels CET MET|Europe/Chisinau \
    Europe/Tiraspol|Europe/Dublin Eire|Europe/Istanbul Asia/Istanbul Turkey|Europe/Kyiv \
    Europe/Kiev Europe/Uzhgorod Europe/Zaporozhye|Europe/Lisbon Portugal WET|Europe/London \
    Europe/Belfast GB GB-Eire|Europe/Moscow W-SU|Europe/Warsaw Poland|Pacific/Auckland \
    NZ|Pacific/Chatham NZ-CHAT|Pacific/Chuuk Pacific/Truk Pacific/Yap|Pacific/Easter \
    Chile/EasterIsland|Pacific/Honolulu HST Pacific/Johnston US/Hawaii|Pacific/Kanton \
    Pacific/Enderbury|Pacific/Kwajalein Kwajalein|Pacific/Pago_Pago Pacific/Samoa \
    US/Samoa|Pacific/Pohnpei Pacific/Ponape|UTC CST6CDT EST5EDT Etc/GMT Etc/GMT+0 Etc/GMT-0 \
    Etc/GMT0 Etc/Greenwich Etc/UCT Etc/UTC Etc/Universal Etc/Zulu GMT GMT+0 GMT-0 GMT0 \
    Greenwich MST7MDT PST8PDT UCT Universal Zulu";
