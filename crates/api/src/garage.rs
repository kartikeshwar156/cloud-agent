//! Client for the storage VM (Garage 2): its admin API for buckets and keys, and the few S3
//! calls needed to empty a bucket, which the admin API can't do.

use anyhow::{bail, Context, Result};
use reqwest::{Method, StatusCode};
use ring::{digest, hmac};
use serde_json::{json, Value};
use services::random_hex;
use services::storage::REGION;

pub struct Garage {
    pub http: reqwest::Client,
    /// `http://172.16.N.2:3903`
    pub admin_url: String,
    /// `http://172.16.N.2:3900`
    pub s3_url: String,
    pub token: String,
}

#[derive(Debug, Clone)]
pub struct Key {
    pub id: String,
    pub secret: String,
}

impl Key {
    /// In the format Garage makes itself.
    pub fn generate() -> Result<Self> {
        Ok(Self { id: format!("GK{}", random_hex(12)?), secret: random_hex(32)? })
    }
}

#[derive(Debug, Clone)]
pub struct Bucket {
    pub id: String,
    pub bytes: u64,
    pub objects: u64,
    pub limit_bytes: Option<u64>,
    /// Ids of the keys that can open it.
    pub keys: Vec<String>,
}

impl Bucket {
    fn parse(v: &Value) -> Result<Self> {
        Ok(Self {
            id: v["id"].as_str().context("a bucket without an id")?.to_string(),
            bytes: v["bytes"].as_u64().unwrap_or(0),
            objects: v["objects"].as_u64().unwrap_or(0),
            limit_bytes: v["quotas"]["maxSize"].as_u64(),
            keys: v["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|k| k["accessKeyId"].as_str().map(str::to_owned))
                .collect(),
        })
    }
}

/// An error answer of the admin API.
#[derive(Debug)]
pub struct GarageError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for GarageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the storage service answered {}: {}", self.status.as_u16(), self.message)
    }
}

impl std::error::Error for GarageError {}

/// True if `e` is an answer of the admin API with this error code.
pub fn is(e: &anyhow::Error, code: &str) -> bool {
    e.downcast_ref::<GarageError>().is_some_and(|g| g.code == code)
}

impl Garage {
    async fn admin(&self, method: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value> {
        let mut req = self.http.request(method, format!("{}{path}", self.admin_url)).bearer_auth(&self.token).query(query);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.with_context(|| format!("calling the storage service at {}", self.admin_url))?;
        let status = resp.status();
        let text = resp.text().await?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if !status.is_success() {
            let message = v["message"].as_str().map_or(text, str::to_owned);
            let code = v["code"].as_str().unwrap_or_default().to_string();
            return Err(GarageError { status, code, message }.into());
        }
        Ok(v)
    }

    pub async fn bucket(&self, name: &str) -> Result<Option<Bucket>> {
        match self.admin(Method::GET, "/v2/GetBucketInfo", &[("globalAlias", name)], None).await {
            Ok(v) => Bucket::parse(&v).map(Some),
            Err(e) if is(&e, "NoSuchBucket") => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn create_bucket(&self, name: &str) -> Result<Bucket> {
        Bucket::parse(&self.admin(Method::POST, "/v2/CreateBucket", &[], Some(json!({ "globalAlias": name }))).await?)
    }

    /// Sets the size limit, and lets web pages from any address use upload and download links:
    /// the signature in the link is what protects the file, not the page it is used on.
    pub async fn configure_bucket(&self, id: &str, limit_bytes: u64) -> Result<()> {
        let body = json!({
            "quotas": { "maxSize": limit_bytes, "maxObjects": null },
            "corsRules": [{
                "AllowedOrigin": ["*"],
                "AllowedMethod": ["GET", "HEAD", "PUT", "POST"],
                "AllowedHeader": ["*"],
                "ExposeHeader": ["ETag"],
                "MaxAgeSeconds": 3600,
            }],
        });
        self.admin(Method::POST, "/v2/UpdateBucket", &[("id", id)], Some(body)).await.map(drop)
    }

    /// True: no bucket at all is left.
    pub async fn is_empty(&self) -> Result<bool> {
        let v = self.admin(Method::GET, "/v2/ListBuckets", &[], None).await?;
        Ok(v.as_array().context("ListBuckets did not answer with a list")?.is_empty())
    }

    /// Makes sure Garage knows the key. Err with code `KeyAlreadyExists`: it was deleted before,
    /// and Garage never takes an id twice.
    pub async fn ensure_key(&self, key: &Key, name: &str) -> Result<()> {
        match self.admin(Method::GET, "/v2/GetKeyInfo", &[("id", &key.id)], None).await {
            Ok(_) => return Ok(()),
            Err(e) if is(&e, "NoSuchAccessKey") => {}
            Err(e) => return Err(e),
        }
        let body = json!({ "accessKeyId": key.id, "secretAccessKey": key.secret, "name": name });
        self.admin(Method::POST, "/v2/ImportKey", &[], Some(body)).await.map(drop)
    }

    /// Succeeds if the key is gone afterwards.
    pub async fn delete_key(&self, id: &str) -> Result<()> {
        match self.admin(Method::POST, "/v2/DeleteKey", &[("id", id)], None).await {
            Err(e) if !is(&e, "NoSuchAccessKey") => Err(e),
            _ => Ok(()),
        }
    }

    /// Gives a key read and write access to a bucket, or takes it away.
    pub async fn set_access(&self, bucket_id: &str, key_id: &str, allow: bool) -> Result<()> {
        let path = if allow { "/v2/AllowBucketKey" } else { "/v2/DenyBucketKey" };
        let permissions = json!({ "read": true, "write": true, "owner": false });
        let body = json!({ "bucketId": bucket_id, "accessKeyId": key_id, "permissions": permissions });
        self.admin(Method::POST, path, &[], Some(body)).await.map(drop)
    }

    /// Deletes a bucket with everything in it and every key that could open it.
    pub async fn delete_bucket(&self, name: &str) -> Result<bool> {
        let Some(bucket) = self.bucket(name).await? else { return Ok(false) };
        // The app's key first, so that nothing is added meanwhile.
        for key in &bucket.keys {
            self.delete_key(key).await?;
        }
        let key = Key::generate()?;
        self.ensure_key(&key, "cloud-agent: emptying a bucket").await?;
        self.set_access(&bucket.id, &key.id, true).await?;
        let body = json!({ "bucketId": bucket.id, "olderThanSecs": 0 });
        self.admin(Method::POST, "/v2/CleanupIncompleteUploads", &[], Some(body)).await?;
        loop {
            let keys = self.list_objects(name, &key).await?;
            if keys.is_empty() {
                break;
            }
            self.delete_objects(name, &key, &keys).await?;
        }
        self.admin(Method::POST, "/v2/DeleteBucket", &[("id", &bucket.id)], None).await?;
        self.delete_key(&key.id).await?;
        Ok(true)
    }

    /// Names of up to 1000 objects.
    async fn list_objects(&self, bucket: &str, key: &Key) -> Result<Vec<String>> {
        let xml = self.s3(Method::GET, bucket, "encoding-type=url&list-type=2&max-keys=1000", String::new(), key).await?;
        tags(&xml, "Key").into_iter().map(percent_decode).collect()
    }

    async fn delete_objects(&self, bucket: &str, key: &Key, objects: &[String]) -> Result<()> {
        let list: String = objects.iter().map(|o| format!("<Object><Key>{}</Key></Object>", xml_escape(o))).collect();
        let body = format!("<Delete xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">{list}<Quiet>true</Quiet></Delete>");
        let xml = self.s3(Method::POST, bucket, "delete=", body, key).await?;
        // One object that can't be deleted does not fail the request.
        if let Some(message) = tags(&xml, "Message").first() {
            bail!("deleting the files of bucket {bucket}: {message}");
        }
        Ok(())
    }

    async fn s3(&self, method: Method, bucket: &str, query: &str, body: String, key: &Key) -> Result<String> {
        let host = self.s3_url.split("://").last().unwrap_or_default();
        let path = format!("/{bucket}");
        let date = amz_date(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs());
        let body_hash = sha256_hex(body.as_bytes());
        let request = SignedRequest { method: method.as_str(), host, path: &path, query, date: &date, body_hash: &body_hash };
        let resp = self
            .http
            .request(method.clone(), format!("{}{path}?{query}", self.s3_url))
            .header("x-amz-date", &date)
            .header("x-amz-content-sha256", &body_hash)
            .header("authorization", request.authorization(key, REGION))
            .body(body)
            .send()
            .await
            .with_context(|| format!("calling the storage service at {}", self.s3_url))?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            bail!("bucket {bucket}: the storage service answered {status}: {text}");
        }
        Ok(text)
    }
}

/// What AWS Signature Version 4 covers of a request. `query` must be sorted and encoded.
struct SignedRequest<'a> {
    method: &'a str,
    host: &'a str,
    path: &'a str,
    query: &'a str,
    /// `20130524T000000Z`
    date: &'a str,
    body_hash: &'a str,
}

impl SignedRequest<'_> {
    /// The `Authorization` header.
    fn authorization(&self, key: &Key, region: &str) -> String {
        const HEADERS: &str = "host;x-amz-content-sha256;x-amz-date";
        let Self { method, host, path, query, date, body_hash } = self;
        let canonical = format!(
            "{method}\n{path}\n{query}\nhost:{host}\nx-amz-content-sha256:{body_hash}\nx-amz-date:{date}\n\n{HEADERS}\n{body_hash}"
        );
        let day = &date[..8];
        let scope = format!("{day}/{region}/s3/aws4_request");
        let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", sha256_hex(canonical.as_bytes()));
        let mut k = hmac_sha256(format!("AWS4{}", key.secret).as_bytes(), day);
        for part in [region, "s3", "aws4_request", &to_sign] {
            k = hmac_sha256(&k, part);
        }
        format!("AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={HEADERS},Signature={}", key.id, hex(&k))
    }
}

fn hmac_sha256(key: &[u8], data: &str) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data.as_bytes()).as_ref().to_vec()
}

fn sha256_hex(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Unix seconds -> `20130524T000000Z`.
fn amz_date(unix: u64) -> String {
    let (days, secs) = (unix / 86_400, unix % 86_400);
    // Days since 0000-03-01, so that leap days come last in a year.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// The text of every `<tag>` in a flat S3 answer.
fn tags<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    xml.split(open.as_str()).skip(1).filter_map(|rest| rest.split_once(close.as_str()).map(|(text, _)| text)).collect()
}

fn percent_decode(s: &str) -> Result<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16));
        match (digit(bytes.next()), digit(bytes.next())) {
            (Some(hi), Some(lo)) => out.push((hi * 16 + lo) as u8),
            _ => bail!("bad percent encoding in {s:?}"),
        }
    }
    Ok(String::from_utf8(out)?)
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c < ' ' => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples in AWS's documentation of Signature Version 4 for S3.
    #[test]
    fn signatures_match_the_aws_examples() {
        let key = Key { id: "AKIAIOSFODNN7EXAMPLE".into(), secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into() };
        let empty = sha256_hex(b"");
        for (query, signature) in [
            ("lifecycle=", "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"),
            ("max-keys=2&prefix=J", "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"),
        ] {
            let r = SignedRequest {
                method: "GET",
                host: "examplebucket.s3.amazonaws.com",
                path: "/",
                query,
                date: "20130524T000000Z",
                body_hash: &empty,
            };
            let auth = r.authorization(&key, "us-east-1");
            assert!(auth.ends_with(&format!("Signature={signature}")), "{auth}");
            assert!(auth.contains("Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,"));
        }
    }

    #[test]
    fn dates() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_369_353_600), "20130524T000000Z");
        assert_eq!(amz_date(1_709_210_096), "20240229T123456Z");
        assert_eq!(amz_date(1_735_689_599), "20241231T235959Z");
    }

    #[test]
    fn object_names_survive_the_round_trip() {
        let xml = "<ListBucketResult><Contents><Key>a%20%26%20b/%C3%A9.jpg</Key><Size>3</Size></Contents>\
                   <Contents><Key>plain</Key></Contents></ListBucketResult>";
        let keys: Vec<String> = tags(xml, "Key").into_iter().map(|k| percent_decode(k).unwrap()).collect();
        assert_eq!(keys, ["a & b/é.jpg", "plain"]);
        assert_eq!(xml_escape("a & <b>\n"), "a &amp; &lt;b&gt;&#10;");
        assert!(percent_decode("%4").is_err());
    }

    #[test]
    fn generated_keys_are_different_each_time() {
        let (a, b) = (Key::generate().unwrap(), Key::generate().unwrap());
        assert!(a.id.starts_with("GK") && a.id.len() == 26 && a.secret.len() == 64);
        assert_ne!(a.id, b.id);
    }
}
