fn main() {
    use std::io::BufRead;
    for line in std::io::stdin().lock().lines() {
        let sample: Value=serde_json::from_str(&line.unwrap()).unwrap();
        #[cfg(brief)]
        let answer = pending_approvals(sample[0].as_array().unwrap(),sample[1].as_u64().unwrap() as usize).unwrap();
        #[cfg(hooks)]
        let answer = extract_ask_user_answers(&sample);
        println!("{}", serde_json::to_string(&answer).unwrap());
    }
}
