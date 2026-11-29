"""Owned local Keycloak software interop; no Taskloom source edits or cloud model.
All credentials, cookies, codes, token responses, JWKS and HTTP traces stay private.
"""

from pathlib import Path
import argparse, base64, copy, datetime, hashlib, http.cookiejar, http.server, ipaddress, json, os, re, secrets, socket, ssl, subprocess, sys, threading, time, traceback, urllib.error, urllib.parse, urllib.request, uuid
import cryptography
from html.parser import HTMLParser
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import rsa
from cryptography.x509.oid import NameOID, ExtendedKeyUsageOID

# This source sidecar runs the pinned runtime; it never rebuilds or edits it.
KEYCLOAK_DIGEST = (
    "sha256:7e66a96e4739239070aeaf72e4c5decf0f7f682cfc725b9f7ea2b336eaba38b3"
)
ROOT = PRIVATE = PUBLIC = DOCKER = None
EXECUTABLES = {}
PINS = {}
DOCKER_ENV = {}
PORTS = {}
IMAGE = SOURCE_COMMIT = None


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def save(path, obj):
    path = Path(path)
    path.write_text(
        json.dumps(obj, ensure_ascii=True, sort_keys=True, indent=2) + "\n",
        encoding="utf-8",
    )


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def command(args, env=None, timeout=60):
    argv = list(map(str, args))
    if argv and argv[0] == str(DOCKER):
        env = DOCKER_ENV
    result = subprocess.run(argv, env=env, capture_output=True, timeout=timeout)
    if result.returncode:
        (PRIVATE / "last-command-error.bin").write_bytes(result.stderr + result.stdout)
        raise RuntimeError("owned command failed; private log retained")
    return result.stdout


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


class Client:
    def __init__(self, context):
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            NoRedirect(),
            urllib.request.HTTPSHandler(context=context),
            urllib.request.HTTPCookieProcessor(self.jar),
        )
        self.events = []

    def request(self, url, method="GET", body=None, headers=None, form=None):
        headers = dict(headers or {})
        if form is not None:
            body = urllib.parse.urlencode(form).encode()
            headers["Content-Type"] = "application/x-www-form-urlencoded"
        elif isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        request = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            response = self.opener.open(request, timeout=10)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            raw = response.read(2 * 1024 * 1024 + 1)
            if len(raw) > 2 * 1024 * 1024:
                raise RuntimeError("response bound exceeded")
            status = response.status
            metadata = dict(response.headers)
            cookies = response.headers.get_all("Set-Cookie", [])
        self.events.append(
            {
                "method": method,
                "url": url,
                "status": status,
                "headers": metadata,
                "set_cookie": cookies,
                "body_sha256": hashlib.sha256(raw).hexdigest(),
            }
        )
        return status, metadata, raw

    def json(self, url, method="GET", body=None, headers=None, form=None):
        status, metadata, raw = self.request(url, method, body, headers, form)
        return status, metadata, json.loads(raw) if raw else None


class LoginForm(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.action = None
        self.fields = {}
        self.inside = False

    def handle_starttag(self, tag, attributes):
        a = dict(attributes)
        if tag == "form" and a.get("id") == "kc-form-login":
            self.action = a.get("action")
            self.inside = True
        elif (
            tag == "input"
            and self.inside
            and a.get("name")
            and a.get("type") not in ("checkbox", "radio")
        ):
            self.fields[a["name"]] = a.get("value", "")

    def handle_endtag(self, tag):
        if tag == "form":
            self.inside = False


def certificates():
    now = datetime.datetime.now(datetime.timezone.utc)
    ca_key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    ca_name = x509.Name(
        [x509.NameAttribute(NameOID.COMMON_NAME, "Taskloom owned local IdP test CA")]
    )
    ca = (
        x509.CertificateBuilder()
        .subject_name(ca_name)
        .issuer_name(ca_name)
        .public_key(ca_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - datetime.timedelta(minutes=5))
        .not_valid_after(now + datetime.timedelta(days=2))
        .add_extension(x509.BasicConstraints(ca=True, path_length=0), critical=True)
        .add_extension(
            x509.KeyUsage(
                digital_signature=True,
                content_commitment=False,
                key_encipherment=False,
                data_encipherment=False,
                key_agreement=False,
                key_cert_sign=True,
                crl_sign=True,
                encipher_only=False,
                decipher_only=False,
            ),
            critical=True,
        )
        .add_extension(
            x509.SubjectKeyIdentifier.from_public_key(ca_key.public_key()),
            critical=False,
        )
        .add_extension(
            x509.AuthorityKeyIdentifier.from_issuer_public_key(ca_key.public_key()),
            critical=False,
        )
        .sign(ca_key, hashes.SHA256())
    )
    key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "localhost")])
    leaf = (
        x509.CertificateBuilder()
        .subject_name(name)
        .issuer_name(ca_name)
        .public_key(key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - datetime.timedelta(minutes=5))
        .not_valid_after(now + datetime.timedelta(days=2))
        .add_extension(
            x509.SubjectAlternativeName(
                [
                    x509.DNSName("localhost"),
                    x509.IPAddress(ipaddress.ip_address("127.0.0.1")),
                ]
            ),
            critical=False,
        )
        .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
        .add_extension(
            x509.KeyUsage(
                digital_signature=True,
                content_commitment=False,
                key_encipherment=True,
                data_encipherment=False,
                key_agreement=False,
                key_cert_sign=False,
                crl_sign=False,
                encipher_only=False,
                decipher_only=False,
            ),
            critical=True,
        )
        .add_extension(
            x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), critical=False
        )
        .add_extension(
            x509.SubjectKeyIdentifier.from_public_key(key.public_key()), critical=False
        )
        .add_extension(
            x509.AuthorityKeyIdentifier.from_issuer_public_key(ca_key.public_key()),
            critical=False,
        )
        .sign(ca_key, hashes.SHA256())
    )
    tls = PRIVATE / "tls"
    tls.mkdir()
    (tls / "ca.pem").write_bytes(ca.public_bytes(serialization.Encoding.PEM))
    (tls / "localhost.pem").write_bytes(
        leaf.public_bytes(serialization.Encoding.PEM)
        + ca.public_bytes(serialization.Encoding.PEM)
    )
    (tls / "localhost.key").write_bytes(
        key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        )
    )
    (tls / "ca.key").write_bytes(
        ca_key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        )
    )
    return ssl.create_default_context(cafile=str(tls / "ca.pem"))


def main():
    for name, pin in PINS.items():
        if sha(EXECUTABLES[name]) != pin:
            raise RuntimeError("immutable binary pin mismatch")
    if (PRIVATE / "run-created.json").exists():
        raise RuntimeError(
            "create-only run; use a separate new directory after inspecting failures"
        )
    identity = uuid.uuid4().hex
    ports = {name: (value or free_port()) for name, value in PORTS.items()}
    kc = "https://localhost:" + str(ports["keycloak_https"])
    backend = "http://127.0.0.1:" + str(ports["keycloak_http"])
    app = "http://127.0.0.1:" + str(ports["taskloom"])
    realm = "taskloom-goal-" + identity[:12]
    issuer = kc + "/realms/" + realm
    client_id = "taskloom-local-browser"
    creds = {
        "administrator": "goal-admin-" + identity[:12],
        "administrator_password": secrets.token_urlsafe(32),
        "users": {
            name: {
                "username": name + "-" + identity[:8],
                "password": secrets.token_urlsafe(32),
            }
            for name in ("alice", "bob", "unmapped")
        },
    }
    save(PRIVATE / "credentials.json", creds)
    save(
        PRIVATE / "run-created.json",
        {"ports": ports, "identity": identity, "realm": realm, "issuer": issuer},
    )
    context = certificates()
    admin_client = Client(context)
    (PRIVATE / "keycloak-data").mkdir()
    (PRIVATE / "keycloak.env").write_text(
        "KC_BOOTSTRAP_ADMIN_USERNAME="
        + creds["administrator"]
        + "\nKC_BOOTSTRAP_ADMIN_PASSWORD="
        + creds["administrator_password"]
        + "\nJAVA_OPTS_APPEND=-XX:ActiveProcessorCount=1 -Xms128m -Xmx384m\n",
        encoding="utf-8",
    )
    name = "taskloom-goal-idp-" + identity[:12]
    container = None
    process = None
    model = None
    model_thread = None
    report = {
        "kind": "real-keycloak-local-software-interop",
        "source_commit": SOURCE_COMMIT,
        "binary_pins": PINS,
        "keycloak_version": "26.8.2",
        "official_image": IMAGE,
        "checks": {},
        "limitations": [
            "Not user-organization IdP or production authentication certification.",
            "Explicit allow_http_loopback_for_tests; HTTPS Keycloak frontend uses a private test CA, Taskloom token exchange and callback use loopback HTTP.",
            "Python HTTP cookie jar/form automation, not a GUI browser, SameSite/CORS/TLS deployment certification.",
            "JWKS pin is host-selected from the owned test software, not independent organizational trust.",
            "No token refresh, remote IdP logout propagation, key rotation or cross-replica browser sessions claimed.",
        ],
        "status": "running",
    }
    save(PUBLIC / "interop-receipt.json", report)

    def check(key, condition, **evidence):
        report["checks"][key] = {
            "status": "passed" if condition else "failed",
            **evidence,
        }
        save(PUBLIC / "interop-receipt.json", report)
        if not condition:
            raise RuntimeError("control failed: " + key)

    try:
        args = [
            DOCKER,
            "run",
            "--pull=never",
            "--cidfile",
            PRIVATE / "container-id.txt",
            "-d",
            "--name",
            name,
            "--label",
            "taskloom.goal=idp-interop-v1",
            "--label",
            "taskloom.owner=" + identity,
            "--cpus",
            "1",
            "--memory",
            "1g",
            "--platform",
            "linux/amd64",
            "-p",
            f"127.0.0.1:{ports['keycloak_http']}:8080",
            "-p",
            f"127.0.0.1:{ports['keycloak_https']}:8443",
            "--env-file",
            PRIVATE / "keycloak.env",
            "-v",
            str(PRIVATE / "tls") + ":/opt/keycloak/conf/goal-tls:ro",
            "-v",
            str(PRIVATE / "keycloak-data") + ":/opt/keycloak/data",
            IMAGE,
            "start-dev",
            "--http-enabled=true",
            "--hostname=" + kc,
            "--https-certificate-file=/opt/keycloak/conf/goal-tls/localhost.pem",
            "--https-certificate-key-file=/opt/keycloak/conf/goal-tls/localhost.key",
            "--hostname-strict=true",
        ]
        container = command(args).decode().strip()
        save(
            PRIVATE / "owned-container.json",
            {"id": container, "name": name, "owner": identity},
        )
        command([DOCKER, "inspect", container])
        (PRIVATE / "container-inspect.json").write_bytes(
            command([DOCKER, "inspect", container])
        )
        ready = False
        for _ in range(120):
            try:
                if (
                    admin_client.request(
                        kc + "/realms/master/.well-known/openid-configuration"
                    )[0]
                    == 200
                ):
                    ready = True
                    break
            except (OSError, urllib.error.URLError):
                pass
            time.sleep(1)
        check("owned_keycloak_https_ready", ready)
        status, _, token = admin_client.json(
            kc + "/realms/master/protocol/openid-connect/token",
            method="POST",
            form={
                "grant_type": "password",
                "client_id": "admin-cli",
                "username": creds["administrator"],
                "password": creds["administrator_password"],
            },
        )
        check("real_keycloak_administration", status == 200)
        save(PRIVATE / "admin-token-response.json", token)
        auth = {"Authorization": "Bearer " + token["access_token"]}

        def admin(path, method="GET", body=None):
            return admin_client.json(
                kc + "/admin/realms/" + path, method=method, body=body, headers=auth
            )

        status, _, _ = admin(
            "",
            method="POST",
            body={
                "realm": realm,
                "enabled": True,
                "sslRequired": "none",
                "registrationAllowed": False,
                "loginWithEmailAllowed": False,
                "eventsEnabled": True,
                "eventsListeners": ["jboss-logging"],
                "adminEventsEnabled": True,
                "adminEventsDetailsEnabled": False,
                "accessTokenLifespan": 300,
            },
        )
        check("fresh_owned_realm_created", status == 201)
        status, _, _ = admin(
            realm + "/clients",
            method="POST",
            body={
                "clientId": client_id,
                "enabled": True,
                "publicClient": True,
                "standardFlowEnabled": True,
                "directAccessGrantsEnabled": False,
                "redirectUris": [app + "/auth/callback"],
                "webOrigins": [app],
                "attributes": {"pkce.code.challenge.method": "S256"},
            },
        )
        check("registered_public_pkce_s256_client", status == 201)
        subjects = {}
        for local, user in creds["users"].items():
            status, headers, _ = admin(
                realm + "/users",
                method="POST",
                body={
                    "username": user["username"],
                    "enabled": True,
                    "firstName": "Dummy",
                    "lastName": local,
                    "email": local + "@taskloom.invalid",
                    "emailVerified": True,
                    "credentials": [
                        {
                            "type": "password",
                            "value": user["password"],
                            "temporary": False,
                        }
                    ],
                },
            )
            if status != 201:
                raise RuntimeError("owned dummy user creation failed")
            subjects[local] = headers.get(
                "Location", headers.get("location", "")
            ).rsplit("/", 1)[-1]
        save(PRIVATE / "subject-map.json", subjects)
        status, _, jwks_raw = admin_client.request(
            issuer + "/protocol/openid-connect/certs"
        )
        jwks = json.loads(jwks_raw)
        (PRIVATE / "jwks-exact-wire.json").write_bytes(jwks_raw)
        check(
            "real_keycloak_jwks_fetched",
            status == 200,
            original_response_sha256=sha(PRIVATE / "jwks-exact-wire.json"),
        )
        save(PRIVATE / "jwks-original.json", jwks)
        projected = {
            "keys": [
                {field: key[field] for field in ("kid", "alg", "use", "kty", "n", "e")}
                for key in jwks["keys"]
                if key.get("alg") == "RS256"
                and key.get("use") == "sig"
                and key.get("kty") == "RSA"
            ]
        }
        save(PRIVATE / "jwks-pinned-projection.json", projected)
        check(
            "pinned_rsa_key_projection_preserves_original_parameters",
            bool(projected["keys"])
            and all(
                any(
                    all(key.get(field) == original.get(field) for field in key)
                    for original in jwks["keys"]
                )
                for key in projected["keys"]
            ),
            original_jwks_sha256=sha(PRIVATE / "jwks-original.json"),
            projected_jwks_sha256=sha(PRIVATE / "jwks-pinned-projection.json"),
        )
        clients = []

        def browser():
            item = Client(context)
            clients.append(item)
            return item

        def authorize(client, url, user):
            for _ in range(8):
                status, headers, raw = client.request(url)
                if status in (302, 303):
                    url = urllib.parse.urljoin(
                        url, headers.get("Location", headers.get("location", ""))
                    )
                    if url.startswith(app + "/auth/callback?"):
                        return url
                    if not url.startswith(kc + "/"):
                        raise RuntimeError("unexpected authorize redirect origin")
                    continue
                if status != 200:
                    raise RuntimeError("authorize response rejected")
                form = LoginForm()
                form.feed(raw.decode("utf-8"))
                if not form.action:
                    raise RuntimeError("real Keycloak password form absent")
                action = urllib.parse.urljoin(url, form.action)
                if not action.startswith(kc + "/"):
                    raise RuntimeError("unexpected login form origin")
                fields = dict(
                    form.fields, username=user["username"], password=user["password"]
                )
                status, headers, raw = client.request(
                    action, method="POST", form=fields
                )
                if status not in (302, 303):
                    (PRIVATE / "unexpected-login-form.html").write_bytes(raw)
                    raise RuntimeError("real password form did not authorize")
                url = urllib.parse.urljoin(
                    action, headers.get("Location", headers.get("location", ""))
                )
                if url.startswith(app + "/auth/callback?"):
                    return url
            raise RuntimeError("authorize redirect bound exceeded")

        def direct_probe(wrong=False):
            client = browser()
            verifier = secrets.token_urlsafe(48)
            nonce = secrets.token_urlsafe(32)
            state = secrets.token_urlsafe(32)
            challenge = (
                base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest())
                .decode()
                .rstrip("=")
            )
            parameters = {
                "response_type": "code",
                "scope": "openid",
                "client_id": client_id,
                "redirect_uri": app + "/auth/callback",
                "state": state,
                "nonce": nonce,
                "code_challenge": challenge,
                "code_challenge_method": "S256",
            }
            callback = authorize(
                client,
                issuer
                + "/protocol/openid-connect/auth?"
                + urllib.parse.urlencode(parameters),
                creds["users"]["alice"],
            )
            query = urllib.parse.parse_qs(urllib.parse.urlsplit(callback).query)
            if query.get("state") != [state] or query.get("iss") != [issuer]:
                raise RuntimeError("provider state/issuer response mismatch")
            status, _, result = client.json(
                backend + "/realms/" + realm + "/protocol/openid-connect/token",
                method="POST",
                form={
                    "grant_type": "authorization_code",
                    "client_id": client_id,
                    "redirect_uri": app + "/auth/callback",
                    "code": query["code"][0],
                    "code_verifier": secrets.token_urlsafe(48) if wrong else verifier,
                },
            )
            save(
                PRIVATE
                / (
                    "wrong-pkce-token-response.json"
                    if wrong
                    else "real-id-token-probe.json"
                ),
                result,
            )
            if wrong:
                return status, None
            if status != 200:
                raise RuntimeError("real PKCE token exchange failed")
            payload = result["id_token"].split(".")[1]
            claims = json.loads(
                base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4))
            )
            save(PRIVATE / "real-id-token-claims.json", claims)
            return status, {
                "jti_present": isinstance(claims.get("jti"), str)
                and bool(claims["jti"]),
                "nonce_matches": claims.get("nonce") == nonce,
                "issuer_matches": claims.get("iss") == issuer,
                "audience_matches": claims.get("aud") == client_id,
                "claim_inspection_only": True,
            }

        wrong, _ = direct_probe(True)
        check(
            "real_keycloak_rejects_wrong_pkce_verifier", wrong == 400, status_code=wrong
        )
        _, claims = direct_probe()
        check(
            "real_keycloak_nonce_issuer_audience",
            all(
                claims[key]
                for key in ("nonce_matches", "issuer_matches", "audience_matches")
            ),
            **claims,
        )
        report["id_token_jti_support"] = claims["jti_present"]
        save(PUBLIC / "interop-receipt.json", report)

        model_calls = []

        class NeverModel(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                model_calls.append(self.path)
                self.send_response(503)
                self.end_headers()

        model = http.server.ThreadingHTTPServer(("127.0.0.1", 0), NeverModel)
        model_thread = threading.Thread(target=model.serve_forever, daemon=True)
        model_thread.start()
        env = dict(
            os.environ,
            TASKLOOM_DATABASE_URL="sqlite://"
            + (PRIVATE / "taskloom.sqlite").as_posix()
            + "?mode=rwc",
            TASKLOOM_IDP_DATABASE="sqlite://"
            + (PRIVATE / "taskloom.sqlite").as_posix()
            + "?mode=rwc",
            TASKLOOM_IDP_MODEL_KEY=secrets.token_urlsafe(24),
        )

        def cli(*args):
            return command([EXECUTABLES["taskloom.exe"], *args], env=env, timeout=45)

        def administrative(*args):
            return command(
                [EXECUTABLES["multiuser_host.exe"], *args], env=env, timeout=45
            )

        configs = {}
        for project in ("a", "b"):
            path = PRIVATE / ("project-" + project + ".json")
            cli("init", path)
            config = json.loads(path.read_bytes())
            config.update(
                state_dir=str(PRIVATE / ("state-" + project)),
                knowledge=False,
                model="local-idp-never-called",
                provider={
                    "type": "openai",
                    "base_url": "http://127.0.0.1:" + str(model.server_port) + "/v1",
                    "key_env": "TASKLOOM_IDP_MODEL_KEY",
                    "namespace": "owned-idp-no-dispatch",
                },
                database={
                    "url_env": "TASKLOOM_IDP_DATABASE",
                    "tenant": "goal-idp",
                    "project": project,
                },
                prices=[
                    {
                        "prefix": "local-idp-never-called",
                        "input_per_million": 1.0,
                        "output_per_million": 1.0,
                    }
                ],
                limits=dict(config["limits"], max_cost_micros=1000),
            )
            save(path, config)
            configs[project] = config
        cli("--config", PRIVATE / "project-a.json", "database-migrate")
        save(PRIVATE / "queue.json", {"max_open_jobs": 4, "max_running": 1})
        for project in ("a", "b"):
            cli(
                "--config",
                PRIVATE / ("project-" + project + ".json"),
                "queue-configure",
                PRIVATE / "queue.json",
                "0",
                "idp-local-operator",
                "owned local IdP no-dispatch control",
            )

        def catalog():
            return json.loads(administrative("catalog"))

        def put_user(local, memberships, enabled=True):
            path = PRIVATE / (local + "-sql-user.json")
            save(path, {"id": local, "enabled": enabled, "memberships": memberships})
            administrative(
                "put-user", path, str(catalog()["revision"]), "idp-local-operator"
            )

        alice_members = [{"tenant": "goal-idp", "project": "a", "role": "reader"}]
        put_user("alice", alice_members)
        put_user("bob", [{"tenant": "goal-idp", "project": "b", "role": "reader"}])
        policy = {
            "issuer": issuer,
            "audience": client_id,
            "algorithm": "RS256",
            "jwks": projected,
            "bindings": [
                {"issuer": issuer, "subject": subjects[local], "user": local}
                for local in ("alice", "bob")
            ],
            "revoked_jti": [],
            "max_token_lifetime_seconds": 600,
        }
        host = {
            "listen": "127.0.0.1:" + str(ports["taskloom"]),
            "database_url_env": "TASKLOOM_IDP_DATABASE",
            "projects": [
                {
                    "tenant": "goal-idp",
                    "project": project,
                    "config": "project-" + project + ".json",
                }
                for project in ("a", "b")
            ],
            "shutdown_grace_seconds": 5,
            "console": True,
            "browser_login": {
                "configuration": {
                    "authorization_endpoint": issuer + "/protocol/openid-connect/auth",
                    "token_endpoint": backend
                    + "/realms/"
                    + realm
                    + "/protocol/openid-connect/token",
                    "client_id": client_id,
                    "client_secret_env": None,
                    "redirect_uri": app + "/auth/callback",
                    "success_path": "/console",
                    "pending_ttl_seconds": 300,
                    "session_ttl_seconds": 300,
                    "max_pending": 32,
                    "max_sessions": 32,
                    "allow_http_loopback_for_tests": True,
                },
                "id_token_policy": policy,
            },
        }
        save(PRIVATE / "host.json", host)
        cli("service-check", PRIVATE / "host.json")
        log = (PRIVATE / "taskloom-service.log").open("wb")
        process = subprocess.Popen(
            [
                str(EXECUTABLES["taskloom.exe"]),
                "service-serve",
                str(PRIVATE / "host.json"),
            ],
            env=env,
            stdout=log,
            stderr=log,
            creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
        )
        save(
            PRIVATE / "owned-taskloom-process.json",
            {"pid": process.pid, "binary_sha256": PINS["taskloom.exe"]},
        )
        probe = browser()
        ready = False
        for _ in range(100):
            if process.poll() is not None:
                raise RuntimeError("source6 service stopped before readiness")
            try:
                if probe.request(app + "/health/ready")[0] == 200:
                    ready = True
                    break
            except (OSError, urllib.error.URLError):
                pass
            time.sleep(0.1)
        check("source6_real_service_sql_readiness", ready)
        api_a = app + "/tenants/goal-idp/projects/a/api"
        api_b = app + "/tenants/goal-idp/projects/b/api"
        check(
            "project_scope_requires_authentication",
            probe.request(api_a + "/queue")[0] == 401,
        )

        def token_events():
            status, _, events = admin(realm + "/events?type=CODE_TO_TOKEN&max=1000")
            if status != 200:
                raise RuntimeError("provider event inspection unavailable")
            return len(events)

        def flow(local):
            client = browser()
            status, headers, _ = client.request(app + "/auth/login")
            if status != 303:
                raise RuntimeError("source6 login start failed")
            location = headers.get("Location", headers.get("location", ""))
            query = urllib.parse.parse_qs(urllib.parse.urlsplit(location).query)
            if query.get("code_challenge_method") != ["S256"] or not all(
                query.get(key) for key in ("nonce", "state", "code_challenge")
            ):
                raise RuntimeError("source6 authorize contract absent")
            callback = authorize(client, location, creds["users"][local])
            return client, callback

        alice, callback = flow("alice")
        binding = [copy.copy(cookie) for cookie in alice.jar]
        before_exchange = token_events()
        foreign = browser()
        check(
            "wrong_browser_binding_refused_before_exchange",
            foreign.request(callback)[0] == 401 and token_events() == before_exchange,
        )
        query = urllib.parse.parse_qs(urllib.parse.urlsplit(callback).query)
        query["state"] = ["f" * 64]
        tampered = app + "/auth/callback?" + urllib.parse.urlencode(query, doseq=True)
        check(
            "wrong_state_refused_before_exchange",
            alice.request(tampered)[0] == 401 and token_events() == before_exchange,
        )
        status, headers, raw = alice.request(callback)
        if not claims["jti_present"]:
            check(
                "unsupported_missing_jti_fails_closed",
                status == 401,
                status_code=status,
            )
            report["status"] = "unsupported-keycloak-id-token-missing-required-jti"
            return
        check(
            "source6_real_pkce_exchange_signature_nonce_mapping_session",
            status == 303
            and headers.get("Location", headers.get("location")) == "/console"
            and token_events() == before_exchange + 1,
            status_code=status,
        )
        replay = browser()
        [replay.jar.set_cookie(cookie) for cookie in binding]
        replay.opener = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            NoRedirect(),
            urllib.request.HTTPSHandler(context=context),
            urllib.request.HTTPCookieProcessor(replay.jar),
        )
        check(
            "callback_replay_never_reexchanges_code",
            replay.request(callback)[0] == 401
            and token_events() == before_exchange + 1,
        )
        status, headers, session = alice.json(app + "/auth/session")
        save(PRIVATE / "alice-session.json", session)
        check(
            "opaque_local_session_no_bearer_or_jwt_in_response",
            status == 200
            and session.get("authenticated") is True
            and session.get("user") == "alice"
            and isinstance(session.get("csrf"), str)
            and all(
                word not in json.dumps(session)
                for word in ("tlm_", "access_token", "id_token", "refresh_token")
            ),
        )
        check(
            "mapped_sql_reader_scope_allowed", alice.request(api_a + "/queue")[0] == 200
        )
        check("other_project_scope_refused", alice.request(api_b + "/queue")[0] == 403)
        good_headers = {"Origin": app, "x-taskloom-csrf": session["csrf"]}
        check(
            "cookie_post_missing_csrf_refused",
            alice.request(
                api_a + "/setup/validate",
                method="POST",
                body=configs["a"],
                headers={"Origin": app},
            )[0]
            == 401,
        )
        check(
            "cookie_post_wrong_origin_refused",
            alice.request(
                api_a + "/setup/validate",
                method="POST",
                body=configs["a"],
                headers={
                    "Origin": "http://127.0.0.1:1",
                    "x-taskloom-csrf": session["csrf"],
                },
            )[0]
            == 401,
        )
        check(
            "cookie_post_exact_origin_csrf_allowed_without_dispatch",
            alice.request(
                api_a + "/setup/validate",
                method="POST",
                body=configs["a"],
                headers=good_headers,
            )[0]
            == 200,
        )
        check(
            "reader_cannot_submit_even_with_valid_csrf",
            alice.request(
                api_a + "/queue/jobs",
                method="POST",
                body={
                    "type": "run",
                    "id": "must-not-be-created",
                    "prompt": "not dispatched",
                },
                headers=good_headers,
            )[0]
            == 403,
        )
        put_user("alice", [])
        check(
            "sql_membership_revocation_immediate",
            alice.request(api_a + "/queue")[0] == 403,
        )
        put_user("alice", alice_members)
        check(
            "restored_sql_membership_uses_existing_session",
            alice.request(api_a + "/queue")[0] == 200,
        )
        current = catalog()
        live = [
            value
            for value in current["tokens"].values()
            if value["user"] == "alice" and not value["revoked"]
        ]
        if len(live) != 1:
            raise RuntimeError("unexpected local browser token inventory")
        administrative("revoke", live[0]["id"], "idp-local-operator")
        check(
            "explicit_local_token_revoke_invalidates_browser",
            alice.request(api_a + "/queue")[0] == 401,
        )
        logout_client, logout_callback = flow("alice")
        status, _, _ = logout_client.request(logout_callback)
        if status != 303:
            raise RuntimeError("second genuine login failed")
        _, _, logout_session = logout_client.json(app + "/auth/session")
        status, _, _ = logout_client.request(
            app + "/auth/logout",
            method="POST",
            headers={"Origin": app, "x-taskloom-csrf": logout_session["csrf"]},
        )
        check(
            "explicit_csrf_logout_revokes_local_session",
            status == 204
            and logout_client.request(api_a + "/queue")[0] == 401
            and all(
                item["revoked"]
                for item in catalog()["tokens"].values()
                if item["user"] == "alice"
            ),
        )
        unmapped, unmapped_callback = flow("unmapped")
        before = len(catalog()["tokens"])
        status, _, _ = unmapped.request(unmapped_callback)
        check(
            "real_unmapped_idp_subject_cannot_provision_or_gain_scope",
            status == 401 and len(catalog()["tokens"]) == before,
        )
        disabled, disabled_callback = flow("alice")
        status, _, _ = disabled.request(disabled_callback)
        if status != 303:
            raise RuntimeError("third genuine login failed")
        put_user("alice", alice_members, enabled=False)
        check(
            "sql_disabled_user_revokes_existing_browser_token",
            disabled.request(api_a + "/queue")[0] == 401
            and all(
                item["revoked"]
                for item in catalog()["tokens"].values()
                if item["user"] == "alice"
            ),
        )
        bob, bob_callback = flow("bob")
        status, _, _ = bob.request(bob_callback)
        check(
            "second_mapped_subject_has_only_its_sql_scope",
            status == 303
            and bob.request(api_b + "/queue")[0] == 200
            and bob.request(api_a + "/queue")[0] == 403,
        )
        _, _, bob_session = bob.json(app + "/auth/session")
        status, _, _ = bob.request(
            app + "/auth/logout",
            method="POST",
            headers={"Origin": app, "x-taskloom-csrf": bob_session["csrf"]},
        )
        check(
            "second_subject_logout_revokes_its_session",
            status == 204 and bob.request(api_b + "/queue")[0] == 401,
        )
        import sqlite3

        with sqlite3.connect(
            "file:" + str(PRIVATE / "taskloom.sqlite") + "?mode=ro", uri=True
        ) as witness:
            job_count = witness.execute(
                "SELECT COUNT(*) FROM taskloom_jobs"
            ).fetchone()[0]
        check(
            "no_model_protocol_requests_or_jobs",
            not model_calls
            and job_count == 0
            and probe.request(app + "/health/ready")[0] == 200,
            model_requests=len(model_calls),
            persisted_jobs=job_count,
        )
        save(PRIVATE / "final-catalog.json", catalog())
        for index, client in enumerate(clients):
            save(PRIVATE / ("http-trace-" + str(index) + ".json"), client.events)
        report["status"] = "passed-local-keycloak-software-contract"
    except Exception as error:
        (PRIVATE / "failure-traceback.txt").write_text(
            traceback.format_exc(), encoding="utf-8"
        )
        report["status"] = "failed"
        report["failure_type"] = type(error).__name__
    finally:
        if process is not None and process.poll() is None:
            process.terminate()
            process.wait(timeout=20)
        if model is not None:
            model.shutdown()
            model.server_close()
            model_thread.join(timeout=5)
        if container is None and (PRIVATE / "container-id.txt").exists():
            container = (
                (PRIVATE / "container-id.txt").read_text(encoding="utf-8").strip()
            )
        if container:
            inspected = json.loads(command([DOCKER, "inspect", container]))[0]
            if (
                inspected["Id"] != container
                or inspected["Config"]["Labels"].get("taskloom.owner") != identity
            ):
                raise RuntimeError("owned cleanup identity mismatch")
            command([DOCKER, "stop", "--time", "30", container], timeout=45)
            (PRIVATE / "keycloak-container.log").write_bytes(
                command([DOCKER, "logs", container])
            )
            command([DOCKER, "rm", container])
            report["owned_container_stopped_and_removed"] = True

        import re

        for control in re.findall(
            r"""check\(\s*["']([a-z0-9_]+)["']""",
            Path(__file__).read_text(encoding="utf-8"),
        ):
            if control not in report["checks"]:
                report["checks"][control] = {
                    "status": (
                        "not_applicable"
                        if control == "unsupported_missing_jti_fails_closed"
                        and report.get("id_token_jti_support")
                        else "not_run"
                    )
                }
        if "clients" in locals():
            for index, client in enumerate(clients):
                save(PRIVATE / ("http-trace-" + str(index) + ".json"), client.events)
        if "admin_client" in locals():
            save(PRIVATE / "admin-http-trace.json", admin_client.events)
        inspection = (
            json.loads((PRIVATE / "container-inspect.json").read_bytes())[0]
            if (PRIVATE / "container-inspect.json").exists()
            else None
        )
        if inspection:
            report["actual_container"] = {
                "image_id": inspection["Image"],
                "image_reference": inspection["Config"]["Image"],
                "id": inspection["Id"],
                "owner_label_verified": inspection["Config"]["Labels"].get(
                    "taskloom.owner"
                )
                == identity,
                "loopback_port_bindings_only": all(
                    item.get("HostIp") == "127.0.0.1"
                    for items in inspection["HostConfig"]["PortBindings"].values()
                    for item in items
                ),
            }
        if (PRIVATE / "keycloak-container.log").exists():
            report["actual_log_version_matches_26_8_2"] = bool(
                re.search(
                    rb"Keycloak\s+26\.8\.2",
                    (PRIVATE / "keycloak-container.log").read_bytes(),
                )
            )
        report["toolchain"] = {
            "python_sha256": sha(sys.executable),
            "python_version": sys.version.split()[0],
            "docker_sha256": sha(DOCKER),
            "cryptography_version": cryptography.__version__,
            "openssl": ssl.OPENSSL_VERSION,
        }
        report["source_identity_provenance"] = (
            "Caller-supplied reviewed source commit plus exact externally pinned runtime/admin bytes; not reverse compilation proof."
        )
        report["script_sha256"] = sha(__file__)
        report["model_requests"] = len(model_calls) if "model_calls" in locals() else 0
        report["allow_http_loopback_for_tests"] = True
        report["transport"] = {
            "authorization": "HTTPS localhost with explicit private test CA",
            "token_exchange": "HTTP 127.0.0.1, same owned Keycloak container",
            "taskloom_callback": "HTTP 127.0.0.1 development cookie",
        }
        report["controls_passed"] = sum(
            item["status"] == "passed" for item in report["checks"].values()
        )
        report["controls_failed"] = sum(
            item["status"] == "failed" for item in report["checks"].values()
        )
        report["controls_not_run"] = sum(
            item["status"] == "not_run" for item in report["checks"].values()
        )
        report["private_evidence_files"] = [
            {
                "relative_path": str(p.relative_to(PRIVATE)),
                "sha256": sha(p),
                "bytes": p.stat().st_size,
            }
            for p in sorted(PRIVATE.rglob("*"))
            if p.is_file()
        ]
        save(PUBLIC / "interop-receipt.json", report)
        print(
            json.dumps(
                {
                    "status": report["status"],
                    "controls_passed": report["controls_passed"],
                    "controls_failed": report["controls_failed"],
                    "model_requests": report["model_requests"],
                    "owned_container_removed": report.get(
                        "owned_container_stopped_and_removed", False
                    ),
                }
            )
        )


def entrypoint(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        type=Path,
        required=True,
        help="New private output directory; never overwritten",
    )
    for role in ("taskloom", "admin", "docker"):
        parser.add_argument("--" + role, type=Path, required=True)
        parser.add_argument("--" + role + "-sha256", required=True)
    parser.add_argument(
        "--python-sha256",
        required=True,
        help="Externally reviewed SHA-256 of this running Python executable",
    )
    parser.add_argument("--cryptography-version", required=True)
    parser.add_argument(
        "--source-commit",
        required=True,
        help="Reviewed source identity associated with the pinned runtime",
    )
    parser.add_argument(
        "--image",
        required=True,
        help="Already cached Keycloak26.8.2 image reference at the fixed official index digest",
    )
    parser.add_argument(
        "--docker-endpoint",
        required=True,
        help="Explicit local npipe:// or unix:// daemon; no context/credential discovery",
    )
    for name in ("keycloak-http", "keycloak-https", "taskloom"):
        parser.add_argument(
            "--" + name + "-port",
            type=int,
            required=True,
            help="Loopback port, or explicit 0 for an OS-selected free port",
        )
    args = parser.parse_args(argv)
    global ROOT, PRIVATE, PUBLIC, DOCKER, EXECUTABLES, PINS, DOCKER_ENV, PORTS, IMAGE, SOURCE_COMMIT
    try:

        def checked_file(path, pin):
            path = Path(path).resolve(strict=True)
            if (
                not path.is_file()
                or re.fullmatch(r"[0-9a-f]{64}", pin) is None
                or sha(path) != pin
            ):
                raise ValueError("explicit tool file/pin mismatch")
            return path

        checked_file(sys.executable, args.python_sha256)
        EXECUTABLES = {
            "taskloom.exe": checked_file(args.taskloom, args.taskloom_sha256),
            "multiuser_host.exe": checked_file(args.admin, args.admin_sha256),
        }
        PINS = {
            "taskloom.exe": args.taskloom_sha256,
            "multiuser_host.exe": args.admin_sha256,
        }
        DOCKER = checked_file(args.docker, args.docker_sha256)
        if cryptography.__version__ != args.cryptography_version:
            raise ValueError(
                "explicit cryptography version mismatch; no automatic installation"
            )
        if re.fullmatch(r"[0-9a-f]{40}", args.source_commit) is None:
            raise ValueError("explicit reviewed source commit required")
        if (
            not args.image.endswith("@" + KEYCLOAK_DIGEST)
            or re.fullmatch(
                r"[a-zA-Z0-9][a-zA-Z0-9./:_-]+@sha256:[0-9a-f]{64}", args.image
            )
            is None
        ):
            raise ValueError(
                "only the pinned official Keycloak26.8.2 content is supported"
            )
        if not args.docker_endpoint.startswith(("npipe://", "unix://")) or any(
            c in args.docker_endpoint for c in "\r\n"
        ):
            raise ValueError(
                "only an explicitly selected local Docker endpoint is supported"
            )
        endpoint = urllib.parse.urlsplit(args.docker_endpoint)
        if endpoint.netloc or endpoint.query or endpoint.fragment:
            raise ValueError("remote or ambiguous Docker endpoint refused")
        if endpoint.scheme == "unix" and not endpoint.path.startswith("/"):
            raise ValueError("local Unix socket requires an absolute path")
        if endpoint.scheme == "npipe" and not endpoint.path.startswith("//./pipe/"):
            raise ValueError("only a local Windows named pipe is supported")
        PORTS = {
            "keycloak_http": args.keycloak_http_port,
            "keycloak_https": args.keycloak_https_port,
            "taskloom": args.taskloom_port,
        }
        if any(not 0 <= value <= 65535 for value in PORTS.values()) or len(
            [v for v in PORTS.values() if v]
        ) != len({v for v in PORTS.values() if v}):
            raise ValueError("ports must be distinct loopback ports or explicit zero")
        ROOT = args.output.resolve()
        if ROOT.exists() or not ROOT.parent.is_dir():
            raise ValueError(
                "new private output directory with existing parent required"
            )
        ROOT.mkdir(mode=0o700)
        PRIVATE = ROOT / "private"
        PUBLIC = ROOT / "public"
        PRIVATE.mkdir(mode=0o700)
        PUBLIC.mkdir(mode=0o700)
        docker_config = PRIVATE / "docker-config"
        docker_config.mkdir(mode=0o700)
        DOCKER_ENV = {
            key: value
            for key, value in os.environ.items()
            if key
            not in {
                "DOCKER_HOST",
                "DOCKER_CONTEXT",
                "DOCKER_CONFIG",
                "DOCKER_AUTH_CONFIG",
                "DOCKER_TLS_VERIFY",
                "DOCKER_CERT_PATH",
            }
        }
        DOCKER_ENV.update(
            DOCKER_HOST=args.docker_endpoint, DOCKER_CONFIG=str(docker_config)
        )
        IMAGE = args.image
        SOURCE_COMMIT = args.source_commit
        save(
            PRIVATE / "caller-inputs.json",
            {
                key: str(value) if isinstance(value, Path) else value
                for key, value in vars(args).items()
            },
        )
        if (
            command([DOCKER, "info", "--format", "{{.OSType}}"], timeout=20)
            .decode()
            .strip()
            != "linux"
        ):
            raise ValueError("the selected daemon must already run Linux containers")
        # No registry access, automatic pulling, login or credential lookup.
        image = json.loads(command([DOCKER, "image", "inspect", IMAGE], timeout=20))[0]
        descriptor = image.get("Descriptor", {}).get("digest")
        if descriptor is not None and descriptor != KEYCLOAK_DIGEST:
            raise ValueError(
                "cached image descriptor differs from official pinned content"
            )
        if not any(
            value.endswith("@" + KEYCLOAK_DIGEST)
            for value in image.get("RepoDigests", [])
        ):
            raise ValueError(
                "cached image lacks the explicitly reviewed official content digest"
            )
        if image.get("Os") != "linux" or image.get("Architecture") != "amd64":
            raise ValueError("this measured profile uses Linux amd64 Keycloak")
        save(
            PUBLIC / "cached-image-identity.json",
            {
                key: image.get(key)
                for key in ("Id", "RepoDigests", "Descriptor", "Architecture", "Os")
            },
        )
        main()
        status = json.loads(
            (PUBLIC / "interop-receipt.json").read_text(encoding="utf-8")
        )["status"]
        return 0 if status == "passed-local-keycloak-software-contract" else 1
    except Exception as error:
        if PRIVATE is not None and PRIVATE.is_dir():
            (PRIVATE / "entrypoint-failure.txt").write_text(
                traceback.format_exc(), encoding="utf-8"
            )
        print(
            "local Keycloak acceptance refused/failed: "
            + type(error).__name__
            + "; inspect only the new private output; no missing result counts as passed",
            file=sys.stderr,
        )
        return 1


if __name__ == "__main__":
    raise SystemExit(entrypoint())
