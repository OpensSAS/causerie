// Emojis courants, par catégorie, avec des mots-clés en français pour la recherche.
// Format : « emoji mot-clé mot-clé… » séparés par « | ».
import { t } from './i18n.js';

const RAW = {
  'Visages': `😀 sourire content heureux|😃 sourire joie|😄 rire sourire|😁 rire dents|😆 mdr rire|😅 gêne sueur ouf|🤣 mdr pleurer rire|😂 rire larmes mdr|🙂 sourire léger|🙃 inversé ironie|😉 clin oeil|😊 timide content|😇 ange innocent|🥰 amour coeurs|😍 amoureux yeux coeur|🤩 étoiles waouh|😘 bisou|😗 bisou|😚 bisou|😋 miam délicieux|😛 langue|😜 langue clin|🤪 fou dingue|😝 langue|🤑 argent|🤗 câlin|🤭 oups main|🤫 chut silence|🤔 réfléchir hmm|🤐 bouche cousue|🤨 sourcil doute|😐 neutre|😑 blasé|😶 sans voix|😏 narquois|😒 agacé|🙄 yeux ciel|😬 grimace gêne|😮‍💨 souffle soupir|🤥 menteur|😌 soulagé|😔 triste pensif|😪 sommeil|🤤 baver|😴 dormir dodo|😷 masque malade|🤒 malade fièvre|🤕 blessé|🤢 nausée|🤮 vomir|🤧 éternuer rhume|🥵 chaud canicule|🥶 froid gel|🥴 étourdi|😵 ko|🤯 explosion cerveau choc|🤠 cowboy|🥳 fête anniversaire|😎 cool lunettes|🤓 intello|🧐 monocle examiner|😕 confus|😟 inquiet|🙁 triste|😮 surpris oh|😯 étonné|😲 stupéfait|😳 rougir gêné|🥺 supplier yeux|😦 inquiet|😧 angoisse|😨 peur|😰 anxieux|😥 déçu soulagé|😢 pleurer triste|😭 sanglot pleurer|😱 cri peur horreur|😖 confus|😣 persévérer|😞 déçu|😓 sueur|😩 épuisé|😫 fatigué|🥱 bâiller ennui|😤 frustré colère|😡 colère rouge|😠 fâché|🤬 jurer insulte|😈 diable malin|💀 mort crâne|💩 caca|🤡 clown|👻 fantôme|👽 extraterrestre|🤖 robot|😺 chat sourire|😹 chat rire|😻 chat amour|🙈 singe voir|🙉 singe entendre|🙊 singe parler`,
  'Gestes': `👍 pouce ok oui bien|👎 pouce bas non|👌 ok parfait|🤌 italien|✌️ paix victoire|🤞 croiser doigts chance|🤟 love|🤘 rock|🤙 appelle|👈 gauche|👉 droite|👆 haut|👇 bas|☝️ index attention|✋ main stop|🤚 main|🖐️ main|🖖 vulcain|👋 salut coucou bonjour|🤝 accord poignée main|👏 bravo applaudir|🙌 hourra|👐 mains|🤲 paumes|🙏 merci prier svp|✍️ écrire|💪 force muscle|🦾 bras|🫶 coeur mains|👀 yeux regarder|👁️ oeil|🧠 cerveau|🫡 salut respect|🤷 sais pas bof|🤦 facepalm consterné|🙋 main levée moi|🙅 non refus|🙆 ok d'accord|💁 info|🙇 excuses courbette|🧑‍💻 développeur ordinateur|👨‍💼 bureau|🏃 courir|🚶 marcher|💃 danser|🕺 danser`,
  'Cœurs': `❤️ coeur amour rouge|🧡 coeur orange|💛 coeur jaune|💚 coeur vert|💙 coeur bleu|💜 coeur violet|🖤 coeur noir|🤍 coeur blanc|🤎 coeur marron|💔 coeur brisé|❣️ coeur|💕 coeurs|💞 coeurs|💓 coeur battre|💗 coeur|💖 coeur étincelle|💘 coeur flèche|💝 coeur cadeau|💯 cent parfait|💢 colère|💥 boum explosion|💫 étourdi|💦 gouttes|💨 vite vent|🕳️ trou|💬 bulle message|💭 pensée|💤 dormir zzz`,
  'Nature': `🐶 chien|🐱 chat|🐭 souris|🐰 lapin|🦊 renard|🐻 ours|🐼 panda|🐨 koala|🐯 tigre|🦁 lion|🐮 vache|🐷 cochon|🐸 grenouille|🐵 singe|🐔 poule|🐧 pingouin|🐦 oiseau|🦆 canard|🦉 hibou|🐝 abeille|🐛 bug insecte|🦋 papillon|🐌 escargot lent|🐢 tortue lent|🐍 serpent|🐙 pieuvre|🐟 poisson|🐬 dauphin|🐳 baleine|🦄 licorne|🌵 cactus|🎄 sapin noël|🌲 arbre|🌳 arbre|🌴 palmier|🌱 pousse|🍀 trèfle chance|🍁 érable automne|🍂 feuilles|🌷 tulipe fleur|🌹 rose fleur|🌻 tournesol|🌸 fleur cerisier|💐 bouquet|🌞 soleil|🌝 lune|⭐ étoile|🌟 étoile brillante|✨ étincelles magie|⚡ éclair|🔥 feu top|🌈 arc-en-ciel|☀️ soleil beau|⛅ nuage soleil|☁️ nuage|🌧️ pluie|⛈️ orage|❄️ neige flocon|☃️ bonhomme neige|🌊 vague|💧 goutte eau`,
  'Nourriture': `🍎 pomme|🍐 poire|🍊 orange|🍋 citron|🍌 banane|🍉 pastèque|🍇 raisin|🍓 fraise|🍒 cerise|🍑 pêche|🥭 mangue|🍍 ananas|🥥 coco|🥝 kiwi|🍅 tomate|🥑 avocat|🥕 carotte|🌽 maïs|🥔 patate|🥐 croissant|🥖 baguette pain|🧀 fromage|🥚 oeuf|🍳 cuisine|🥞 crêpes|🥓 bacon|🍔 burger|🍟 frites|🍕 pizza|🌭 hot-dog|🥪 sandwich|🌮 taco|🍝 pâtes|🍜 ramen|🍣 sushi|🍦 glace|🍩 donut|🍪 cookie biscuit|🎂 gâteau anniversaire|🍰 gâteau|🧁 cupcake|🍫 chocolat|🍬 bonbon|🍿 popcorn|☕ café|🍵 thé|🧃 jus|🥤 soda|🍺 bière|🍻 santé bières|🥂 champagne trinquer|🍷 vin|🥃 whisky|🍸 cocktail|🍾 champagne bouteille`,
  'Activités': `⚽ foot|🏀 basket|🏈 football|⚾ baseball|🎾 tennis|🏐 volley|🏉 rugby|🎱 billard|🏓 ping-pong|🏸 badminton|⛳ golf|🚴 vélo|🏊 nager|🏆 trophée victoire|🥇 médaille or premier|🥈 argent deuxième|🥉 bronze troisième|🏅 médaille|🎯 cible objectif|🎮 jeu vidéo|🎲 dé|🧩 puzzle|🎨 peinture art|🎭 théâtre|🎬 cinéma film|🎤 micro chanter|🎧 casque musique|🎵 note musique|🎶 musique|🎸 guitare|🎹 piano|🥁 batterie|🎉 fête bravo|🎊 confettis|🎈 ballon|🎁 cadeau|🎀 noeud|🎃 halloween|🎄 noël|🎆 feu artifice`,
  'Objets': `💻 ordinateur|🖥️ écran|⌨️ clavier|🖱️ souris|📱 téléphone portable|☎️ téléphone|📞 appel|📧 email mail|✉️ enveloppe courrier|📨 message|📩 reçu|📤 envoyé|📥 boîte|📦 colis paquet|📝 note écrire|📄 document page|📃 page|📑 onglets|📊 graphique stats|📈 hausse croissance|📉 baisse|📅 calendrier date|📆 agenda|🗓️ planning|📌 punaise épingle|📍 lieu|📎 trombone|✂️ ciseaux|🖊️ stylo|✏️ crayon|🔍 chercher loupe|🔒 verrou sécurité|🔓 ouvert|🔑 clé|🔨 marteau|🛠️ outils|⚙️ réglage engrenage|🧰 boîte outils|🔧 clé|💡 idée ampoule|🔋 batterie|🔌 prise|💰 argent sac|💶 euro billet|💳 carte|🧾 reçu facture|⏰ réveil|⏳ sablier attente|⌛ temps|⏱️ chrono|🕐 heure|🔔 cloche notification|🔕 muet|📣 annonce|📢 haut-parleur|🎙️ micro|📷 photo|📹 vidéo caméra|🎥 film|📺 télé|📚 livres|📖 livre lire|🗂️ dossiers|📁 dossier|🗑️ poubelle|🛒 panier|🚗 voiture|🚕 taxi|🚌 bus|🚆 train|✈️ avion voyage|🚀 fusée lancement|🛰️ satellite|🏠 maison|🏢 bureau immeuble|🏥 hôpital|🏫 école|⛪ église|🏖️ plage vacances|⛰️ montagne|🗺️ carte`,
  'Symboles': `✅ fait valide oui|☑️ coché|✔️ ok|❌ non erreur croix|❎ croix|➕ plus|➖ moins|➗ diviser|✖️ fois|❓ question|❔ question|❗ attention important|❕ exclamation|‼️ urgent|⁉️ quoi|⚠️ attention danger|🚫 interdit|⛔ stop interdit|🛑 stop|🔴 rouge|🟠 orange|🟡 jaune|🟢 vert|🔵 bleu|🟣 violet|⚫ noir|⚪ blanc|🟥 carré rouge|🟩 carré vert|🟦 carré bleu|⬆️ haut|⬇️ bas|⬅️ gauche|➡️ droite|↩️ retour|🔄 actualiser|🔁 répéter|▶️ lecture|⏸️ pause|⏹️ stop|⏩ avance|🆕 nouveau|🆗 ok|🆘 sos aide|🔝 top|💲 dollar|©️ copyright|®️ marque|™️ marque|♻️ recycler|🏁 drapeau arrivée fin|🚩 drapeau|🇫🇷 france drapeau|🇪🇺 europe|🇧🇪 belgique|🇨🇭 suisse|🇨🇦 canada|🇬🇧 royaume-uni|🇺🇸 usa|🇩🇪 allemagne|🇪🇸 espagne|🇮🇹 italie`,
};

export const EMOJI_CATEGORIES = Object.entries(RAW).map(([name, list]) => ({
  name: t(name),
  emojis: list.split('|').map((entry) => {
    const [emoji, ...words] = entry.trim().split(/\s+/);
    return { emoji, words: words.join(' ') };
  }),
}));

const ALL = EMOJI_CATEGORIES.flatMap((c) => c.emojis);
const fold = (s) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();

export function searchEmojis(query) {
  const q = fold(query.trim());
  if (!q) return [];
  return ALL.filter((e) => fold(e.words).split(' ').some((w) => w.startsWith(q)) || fold(e.words).includes(q)).slice(0, 64);
}

// Emojis récemment utilisés (gardés dans ce navigateur).
const RECENT_KEY = 'causerie.emojis';
export function recentEmojis() {
  try {
    return JSON.parse(localStorage.getItem(RECENT_KEY)) ?? [];
  } catch {
    return [];
  }
}
export function rememberEmoji(emoji) {
  const list = [emoji, ...recentEmojis().filter((e) => e !== emoji)].slice(0, 24);
  localStorage.setItem(RECENT_KEY, JSON.stringify(list));
}
