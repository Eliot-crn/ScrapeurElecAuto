"""Préparation des messages avant indexation : langue, date, véhicule, informations clés."""
from .dates import iso, parse_date
from .extract import find_tags, find_vehicle
from .langdetect import detect


def thread_vehicle(title, first_text="", forum_name=""):
    v = find_vehicle((title or "") + "\n" + (first_text or "")[:3000], context=forum_name or "")
    return v


def prepare_post(content, title="", site_lang=None, author=None, date_raw=None, date=None, ext_id=None,
                 url=None, position=None, is_title=False, tvehicle=None):
    content = content or ""
    default_lang = site_lang if site_lang and site_lang != "auto" else None
    lang = detect(content if len(content) >= 20 else (title + " " + content), default=default_lang)
    posted_at = None
    if date is not None:
        posted_at = iso(date)
    elif date_raw:
        posted_at = iso(parse_date(date_raw, lang=lang or default_lang))
    vehicle = None
    if content and not is_title:
        vehicle = find_vehicle(content, context=title or "")
    if (not vehicle or not vehicle.get("model")) and tvehicle:
        if not vehicle or vehicle.get("make") == tvehicle.get("make"):
            vehicle = tvehicle
    tags = find_tags((title + "\n" + content) if is_title else content)
    return {"ext_id": ext_id, "url": url, "position": position, "author": (author or "").strip()[:120] or None,
            "posted_at": posted_at, "date_raw": (date_raw or "")[:120] or None, "content": content,
            "lang": lang, "vehicle": vehicle, "tags": tags, "is_title": bool(is_title)}
