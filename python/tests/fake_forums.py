"""Faux forums locaux (phpBB, XenForo, vBulletin 4, MyBB, SMF, Discourse, site protégé) pour tester
le scraper sans toucher aux vrais sites. Le HTML est écrit pour ces tests (structure typique de chaque moteur).

Lancement manuel :  python tests/fake_forums.py 5055
"""
import html
import json
import sys

from flask import Flask, Response, request

app = Flask(__name__)

POSTS = [
    ("fr", "Bonjour, ma Peugeot 307 1.6 HDi de 2006 ne démarre plus. Le démarreur tourne mais rien. "
           "Code P0335 capteur PMH, calculateur EDC16C34."),
    ("fr", "Vérifie le capteur PMH et le faisceau, il doit faire environ 800 ohms. Regarde aussi le fusible F12."),
    ("en", "My VW Golf 4 1.9 TDI won't start, cranks but no start. Immobilizer light flashing, VCDS shows 01176."),
    ("en", "Read the 24C02 eeprom of the cluster with a CH341A and check the immo data."),
    ("es", "Mi Seat Ibiza 1.9 TDI no arranca, el motor de arranque gira pero no arranca. Testigo de inmovilizador."),
    ("de", "Mein BMW E90 320d N47 springt nicht an, Fehlercode 2AAF, Steuergerät DDE 7. Batterie ist neu."),
    ("ar", "السيارة هيونداي اكسنت 2012 لا تشتغل، المارش يدور ولكن المحرك لا يعمل. فحصت البطارية والفيوزات."),
    ("fr", "Renault Clio III 1.5 dCi K9K : voyant moteur allumé, perte de puissance, défaut DF025 vanne EGR."),
    ("en", "Clio 3 1.5 dCi limp mode, EGR valve stuck, cleaned it and the loss of power is gone."),
    ("it", "Fiat Punto 1.3 Multijet non parte, spia avaria motore accesa, centralina Marelli MJD 6F3."),
    ("fr", "Airbag Mégane II : voyant airbag allumé, calculateur airbag à réinitialiser (crash data)."),
    ("ru", "Форд Фокус 2 1.6 не заводится, стартер крутит. Ошибка P0230, проверил реле бензонасоса."),
]


def post_text(i):
    lang, txt = POSTS[i % len(POSTS)]
    return txt + f" (message n°{i})"


def threads_for(forum_id, n=7):
    return [{"id": forum_id * 100 + k, "title": POSTS[(forum_id * 3 + k) % len(POSTS)][1][:60],
             "replies": 3 + (k % 4)} for k in range(n)]


def page(body, title="Forum", extra_head=""):
    return f"<!DOCTYPE html><html><head><meta charset='utf-8'><title>{html.escape(title)}</title>{extra_head}" \
           f"</head><body>{body}</body></html>"


@app.route("/robots.txt")
def robots():
    return Response("User-agent: *\nDisallow: /private/\nDisallow: /phpbb/memberlist.php\n", mimetype="text/plain")


# ----------------------------------------------------------------------------- phpBB 3
@app.route("/phpbb/")
@app.route("/phpbb/index.php")
def phpbb_index():
    rows = "".join(f'<li class="row"><dl><dt><a href="./viewforum.php?f={f}" class="forumtitle">Forum {f}</a>'
                   f'</dt></dl></li>' for f in (1, 2))
    return page(f'<meta name="generator" content="phpBB"><div class="forabg"><ul class="topiclist forums">{rows}</ul></div>'
                f'<a href="./memberlist.php">Membres</a><a href="./ucp.php?mode=login">Connexion</a>', "Index phpBB")


@app.route("/phpbb/viewforum.php")
def phpbb_forum():
    f = int(request.args.get("f", 1))
    start = int(request.args.get("start", 0))
    ths = threads_for(f, 7)
    if f == 2:
        ths.append({"id": 99, "title": "Sujet réservé aux membres : clé perdue Laguna", "replies": 2})
    per = 5
    sel = ths[start:start + per]
    rows = "".join(
        f'<li class="row"><dl class="row-item"><dt><div class="list-inner"><a href="./viewtopic.php?f={f}&amp;t={t["id"]}" '
        f'class="topictitle">{html.escape(t["title"])}</a></div></dt><dd class="posts">{t["replies"]} '
        f'<dfn>Réponses</dfn></dd><dd class="lastpost"><span>par <a>bob</a> » <time datetime="2024-0{1 + t["id"] % 8}-1'
        f'{t["id"] % 9}T10:00:00+00:00">Lun 1 Jan 2024</time></span></dd></dl></li>' for t in sel)
    nav = f'<li class="arrow next"><a href="./viewforum.php?f={f}&amp;start={start + per}">Suivante</a></li>' \
        if start + per < len(ths) else ""
    return page(f'<meta name="generator" content="phpBB"><h2 class="forum-title"><a>Forum {f}</a></h2>'
                f'<ul class="topiclist topics">{rows}</ul><div class="pagination"><ul>{nav}</ul></div>', f"Forum {f}")


@app.route("/phpbb/viewtopic.php")
def phpbb_topic():
    t = int(request.args.get("t", 1))
    if t == 99:
        return Response(page("<p>Vous devez être enregistré et connecté pour consulter ce sujet.</p>"
                             "<form><input type='text' name='username'><input type='password' name='password'></form>",
                             "Connexion"), status=403)
    start = int(request.args.get("start", 0))
    n_posts = 8
    per = 5
    posts = ""
    for i in range(start, min(start + per, n_posts)):
        pid = t * 1000 + i
        posts += (f'<div id="p{pid}" class="post bg2"><div class="inner"><div class="postbody"><div id="post_content{pid}">'
                  f'<h3><a href="#p{pid}">Re: sujet</a></h3><p class="author"><a href="./viewtopic.php?p={pid}#p{pid}">'
                  f'</a>par <strong><a href="./memberlist.php?mode=viewprofile&amp;u=2" class="username">user{i}</a>'
                  f'</strong> » <time datetime="2024-03-0{1 + i}T1{i}:15:00+00:00">Ven 1 Mar 2024</time></p>'
                  f'<div class="content">{html.escape(post_text(t + i))}<blockquote><cite>X a écrit :</cite>'
                  f'texte cité à ignorer</blockquote></div></div></div></div></div>')
    nav = f'<li class="arrow next"><a href="./viewtopic.php?f=1&amp;t={t}&amp;start={start + per}">Suivante</a></li>' \
        if start + per < n_posts else ""
    return page(f'<meta name="generator" content="phpBB"><h2 class="topic-title"><a href="./viewtopic.php?t={t}">'
                f'Sujet {t} : {html.escape(POSTS[t % len(POSTS)][1][:50])}</a></h2>'
                f'<div class="breadcrumbs"><span class="crumb"><a href="./index.php"><span>Index</span></a></span>'
                f'<span class="crumb"><a href="./viewforum.php?f=1"><span>Électronique</span></a></span></div>'
                f'{posts}<div class="pagination"><ul>{nav}</ul></div>', f"Sujet {t}")


# ----------------------------------------------------------------------------- XenForo 2
@app.route("/xf/")
def xf_index():
    nodes = "".join(f'<div class="node node--forum"><div class="node-main"><h3 class="node-title">'
                    f'<a href="/xf/forums/diagnostic.{f}/">Diagnostic {f}</a></h3></div></div>' for f in (3,))
    return page(f'<html id="XF"><div class="block-body">{nodes}</div>', "XF index")


@app.route("/xf/forums/<slug>/")
@app.route("/xf/forums/<slug>/page-<int:pg>")
def xf_forum(slug, pg=1):
    f = int(slug.split(".")[-1])
    ths = threads_for(f, 6)
    per = 4
    sel = ths[(pg - 1) * per: pg * per]
    items = "".join(
        f'<div class="structItem structItem--thread"><div class="structItem-cell structItem-cell--main">'
        f'<div class="structItem-title"><a href="/xf/forums/-/?prefix_id=1" class="labelLink">Résolu</a>'
        f'<a href="/xf/threads/sujet.{t["id"]}/">{html.escape(t["title"])}</a></div></div>'
        f'<div class="structItem-cell structItem-cell--meta"><dl class="pairs pairs--justified"><dt>Réponses</dt>'
        f'<dd>{t["replies"]}</dd></dl></div><div class="structItem-cell structItem-cell--latest">'
        f'<time class="structItem-latestDate u-dt" datetime="2024-05-0{1 + t["id"] % 8}T08:00:00+0000" '
        f'data-time="{1714550400 + t["id"] * 3600}">5 mai 2024</time></div></div>' for t in sel)
    nav = f'<a href="/xf/forums/{slug}/page-{pg + 1}" class="pageNav-jump pageNav-jump--next">Suivant</a>' \
        if pg * per < len(ths) else ""
    return page(f'<html id="XF"><h1 class="p-title-value">Diagnostic {f}</h1><div class="structItemContainer">'
                f'{items}</div><div class="pageNav">{nav}</div>', f"Forum {f}")


@app.route("/xf/threads/<slug>/")
@app.route("/xf/threads/<slug>/page-<int:pg>")
def xf_thread(slug, pg=1):
    t = int(slug.split(".")[-1])
    n_posts, per = 6, 4
    arts = ""
    for i in range((pg - 1) * per, min(pg * per, n_posts)):
        pid = t * 1000 + i
        arts += (f'<article class="message message--post" data-author="membre{i}" data-content="post-{pid}" '
                 f'id="js-post-{pid}"><div class="message-attribution"><a href="/xf/threads/{slug}/post-{pid}">'
                 f'<time class="u-dt" datetime="2024-05-1{i}T09:3{i}:00+0200" data-time="{1715326200 + i * 86400}">'
                 f'10 mai</time></a></div><div class="message-body"><div class="bbWrapper">'
                 f'{html.escape(post_text(t + i + 2))}<blockquote class="bbCodeBlock bbCodeBlock--quote">cité</blockquote>'
                 f'</div></div></article>')
    nav = f'<a class="pageNav-jump pageNav-jump--next" href="/xf/threads/{slug}/page-{pg + 1}">Suivant</a>' \
        if pg * per < n_posts else ""
    return page(f'<html id="XF"><h1 class="p-title-value">Sujet XF {t}</h1><ul class="p-breadcrumbs">'
                f'<li><a href="/xf/"><span>Forums</span></a></li><li><a href="/xf/forums/diagnostic.3/"><span>'
                f'Diagnostic</span></a></li></ul>{arts}<div class="pageNav">{nav}</div>', f"Sujet {t}")


# ----------------------------------------------------------------------------- vBulletin 4
@app.route("/vb4/forum.php")
def vb4_index():
    return page('<meta name="generator" content="vBulletin 4.2.5"><ol><li class="forumbit_post"><h2 class="forumtitle">'
                '<a href="forumdisplay.php?f=5">ECU &amp; Immo</a></h2></li></ol>', "vB4")


@app.route("/vb4/forumdisplay.php")
def vb4_forum():
    f = int(request.args.get("f", 5))
    pg = int(request.args.get("page", 1))
    ths = threads_for(f, 5)
    per = 3
    sel = ths[(pg - 1) * per: pg * per]
    lis = "".join(
        f'<li class="threadbit" id="thread_{t["id"]}"><div class="threadinfo"><h3 class="threadtitle">'
        f'<a class="title" href="showthread.php?t={t["id"]}">{html.escape(t["title"])}</a></h3></div>'
        f'<ul class="threadstats td alt"><li>Réponses: <a href="misc.php?do=whoposted&t={t["id"]}">{t["replies"]}</a></li>'
        f'<li>Affichages: 120</li></ul><dl class="threadlastpost td"><dd><a>bob</a></dd><dd>02-1{t["id"] % 9}-2023, '
        f'<span class="time">10:12 AM</span></dd></dl></li>' for t in sel)
    nav = f'<span class="prev_next"><a rel="next" href="forumdisplay.php?f={f}&amp;page={pg + 1}">Suivant</a></span>' \
        if pg * per < len(ths) else ""
    return page(f'<meta name="generator" content="vBulletin 4.2.5"><ol class="threads">{lis}</ol>'
                f'<div class="pagination">{nav}</div>', "vB4 forum")


@app.route("/vb4/showthread.php")
def vb4_thread():
    t = int(request.args.get("t", 1))
    lis = ""
    for i in range(4):
        pid = t * 1000 + i
        lis += (f'<li class="postbitlegacy postbitim postcontainer" id="post_{pid}"><div class="posthead">'
                f'<span class="postdate old"><span class="date">08-1{i}-2023,&nbsp;<span class="time">10:1{i} AM'
                f'</span></span></span><span class="nodecontrols"><a name="post{pid}" href="showthread.php?t={t}'
                f'&amp;p={pid}#post{pid}" class="postcounter">#{i + 1}</a></span></div><div class="userinfo">'
                f'<a class="username" href="member.php?u=1"><strong>vbuser{i}</strong></a></div><div class="postdetails">'
                f'<div class="postbody"><div class="content"><div id="post_message_{pid}"><blockquote class="postcontent '
                f'restore">{html.escape(post_text(t + i + 5))}</blockquote></div></div></div></div></li>')
    return page(f'<meta name="generator" content="vBulletin 4.2.5"><span class="threadtitle"><a>Sujet vB {t}</a></span>'
                f'<ol id="posts">{lis}</ol>', f"vB thread {t}")


# ----------------------------------------------------------------------------- MyBB
@app.route("/mybb/index.php")
def mybb_index():
    return page('<!-- Powered By MyBB --><table><tr><td class="trow1"><strong><a href="forumdisplay.php?fid=7">'
                'Électricité auto</a></strong></td></tr></table><input type="hidden" name="my_post_key" value="x">',
                "MyBB")


@app.route("/mybb/forumdisplay.php")
def mybb_forum():
    f = int(request.args.get("fid", 7))
    ths = threads_for(f, 4)
    rows = "".join(
        f'<tr class="inline_row"><td class="trow1"><span class=" subject_old" id="tid_{t["id"]}">'
        f'<a href="showthread.php?tid={t["id"]}">{html.escape(t["title"])}</a></span></td>'
        f'<td class="trow1" align="center"><a href="misc.php?action=whoposted&amp;tid={t["id"]}">{t["replies"]}</a></td>'
        f'<td class="trow1"><span class="lastpost smalltext">04-0{1 + t["id"] % 8}-2024, 09:15 PM<br>'
        f'<a href="#">Dernier message</a></span></td></tr>' for t in ths)
    return page(f'<input type="hidden" name="my_post_key" value="x"><table class="tborder">{rows}</table>', "MyBB forum")


@app.route("/mybb/showthread.php")
def mybb_thread():
    t = int(request.args.get("tid", 1))
    posts = ""
    for i in range(3):
        pid = t * 1000 + i
        posts += (f'<div class="post " style="" id="post_{pid}"><div class="post_author"><div class="author_information">'
                  f'<strong><span class="largetext"><a href="member.php?action=profile&amp;uid=1">mybbuser{i}</a>'
                  f'</span></strong></div></div><div class="post_content"><div class="post_head"><span class="post_date">'
                  f'<span title="04-0{1 + i}-2024, 08:00 PM">il y a {i + 2} jours</span></span>'
                  f'<a href="showthread.php?tid={t}&amp;pid={pid}#pid{pid}">#{i + 1}</a></div>'
                  f'<div class="post_body scaleimages" id="pid_{pid}">{html.escape(post_text(t + i + 7))}</div></div></div>')
    return page(f'<input type="hidden" name="my_post_key" value="x"><table><tr><td class="thead"><div><strong>'
                f'Sujet MyBB {t}</strong></div></td></tr></table><div id="posts">{posts}</div>', f"MyBB thread {t}")


# ----------------------------------------------------------------------------- SMF
@app.route("/smf/index.php")
def smf():
    if "board" in request.args:
        b = int(request.args["board"].split(".")[0])
        ths = threads_for(b, 3)
        rows = "".join(f'<tr><td class="subject windowbg2"><div><span id="msg_{t["id"] * 10}"><a href="index.php?topic='
                       f'{t["id"]}.0">{html.escape(t["title"])}</a></span></div></td><td class="stats windowbg">'
                       f'{t["replies"]} Réponses<br>50 Vues</td><td class="lastpost windowbg2">'
                       f'<a href="#">par x</a><br>March 0{1 + t["id"] % 8}, 2022, 10:12:11 AM</td></tr>' for t in ths)
        return page(f'<script>var smf_scripturl = "index.php";</script><table class="table_grid">{rows}</table>', "SMF")
    if "topic" in request.args:
        t = int(request.args["topic"].split(".")[0])
        posts = ""
        for i in range(3):
            mid = t * 1000 + i
            posts += (f'<div class="windowbg"><div class="post_wrapper"><div class="poster"><h4><a href="#">smf{i}</a></h4>'
                      f'</div><div class="postarea"><div class="keyinfo"><h5><a href="index.php?topic={t}.msg{mid}#msg{mid}">'
                      f'Re: sujet</a></h5><div class="smalltext">« Réponse #{i} le: 03 mars 2022 à 10:1{i} »</div></div>'
                      f'<div class="post"><div class="inner" id="msg_{mid}">{html.escape(post_text(t + i + 9))}</div></div>'
                      f'</div></div></div>')
        return page(f'<script>var smf_scripturl = "index.php";</script><h3 id="top_subject">Sujet SMF {t}</h3>{posts}',
                    "SMF topic")
    return page('<script>var smf_scripturl = "index.php";</script><a class="subject" href="index.php?board=9.0">'
                'Injection diesel</a>', "SMF index")


# ----------------------------------------------------------------------------- Discourse (API JSON)
@app.route("/discourse/")
def disc_home():
    return page('<meta name="generator" content="Discourse 3.2.0 - https://github.com/discourse/discourse">', "Disc")


@app.route("/discourse/categories.json")
def disc_cats():
    return {"category_list": {"categories": [{"id": 1, "name": "Repair", "subcategory_list": []}]}}


@app.route("/discourse/latest.json")
def disc_latest():
    pg = int(request.args.get("page", 0))
    if pg > 1:
        return {"topic_list": {"topics": []}}
    topics = [{"id": 500 + pg * 10 + k, "title": f"Discourse topic {pg}-{k}", "slug": f"topic-{pg}-{k}",
               "posts_count": 3, "last_posted_at": f"2024-06-0{1 + k}T10:00:00.000Z", "category_id": 1}
              for k in range(3)]
    return {"topic_list": {"topics": topics, "more_topics_url": "/latest?page=%d" % (pg + 1) if pg < 1 else None}}


@app.route("/discourse/t/<int:tid>.json")
def disc_topic(tid):
    posts = [{"id": tid * 10 + i, "post_number": i + 1, "username": f"disc{i}",
              "created_at": f"2024-06-0{1 + i}T1{i}:00:00.000Z",
              "cooked": f"<p>{html.escape(post_text(tid + i))}</p><aside class='quote'><blockquote>q</blockquote></aside>"}
             for i in range(2)]
    return {"title": f"Discourse topic {tid}", "post_stream": {"posts": posts,
                                                               "stream": [p["id"] for p in posts] + [tid * 10 + 2]}}


@app.route("/discourse/t/<int:tid>/posts.json")
def disc_posts(tid):
    ids = [int(x) for x in request.args.getlist("post_ids[]")]
    return {"post_stream": {"posts": [{"id": i, "post_number": 3, "username": "late", "created_at":
                                       "2024-06-09T10:00:00.000Z", "cooked": f"<p>{html.escape(post_text(i))}</p>"}
                                      for i in ids]}}


# ----------------------------------------------------------------------------- site protégé
@app.route("/cf/")
def cf():
    return Response("<!DOCTYPE html><html><head><title>Just a moment...</title></head><body>"
                    "<script src='/cdn-cgi/challenge-platform/h/b/orchestrate/chl_page/v1'></script>"
                    "<div id='cf_chl_opt'></div></body></html>", status=403, headers={"cf-mitigated": "challenge"})


@app.route("/private/")
def private():
    return page("secret")


if __name__ == "__main__":
    app.run(port=int(sys.argv[1]) if len(sys.argv) > 1 else 5055)
