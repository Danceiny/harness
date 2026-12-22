use serde_json::Value;
type Project = Vec<Value>;
type Result<T> = std::result::Result<T,String>;
mod auth {
    use super::*;
    pub fn pending(p: Option<&Project>) -> Result<Vec<Value>> { Ok(p.unwrap().clone()) }
}
