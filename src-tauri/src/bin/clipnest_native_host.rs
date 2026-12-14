use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, fs, io::{self, BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex}, thread};
const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Request { id: Option<Value>, action: String, url: String, quality: Option<String> }

fn send(writer: &Arc<Mutex<io::Stdout>>, value: Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(&value)?;
    if bytes.len() > MAX_MESSAGE_BYTES { return Err(io::Error::new(io::ErrorKind::InvalidData, "Native Messaging response exceeded 1 MB.")); }
    let mut output = writer.lock().map_err(|_| io::Error::other("Native Messaging output lock failed."))?;
    output.write_all(&(bytes.len() as u32).to_le_bytes())?;
    output.write_all(&bytes)?;
    output.flush()
}
fn send_error(writer: &Arc<Mutex<io::Stdout>>, id: &Value, message: &str) {
    let _ = send(writer, json!({"id":id,"type":"result","ok":false,"error":message}));
}
fn validate_youtube_url(input: &str) -> Result<String,String> {
    let value=input.trim();
    if value.len()>2048 || !(value.starts_with("https://")||value.starts_with("http://")) { return Err("Please provide a valid YouTube video URL.".into()); }
    let rest=value.split_once("://").map(|(_,r)|r).unwrap_or("");
    let host=rest.split('/').next().unwrap_or("").split('@').next_back().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
    if !matches!(host.as_str(),"youtube.com"|"www.youtube.com"|"m.youtube.com"|"music.youtube.com"|"youtu.be") { return Err("Only youtube.com and youtu.be links are supported.".into()); }
    if rest.split('/').skip(1).next().unwrap_or("").is_empty() { return Err("The YouTube URL does not contain a video path.".into()); }
    Ok(value.to_string())
}
fn tools_directory()->Result<PathBuf,String>{
    let local=env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or("Windows LOCALAPPDATA is unavailable. Run ClipNest Desktop once first.")?;
    [local.join("com.ragheb.clipnest/tools"),local.join("ClipNest/tools"),local.join("Ragheb/ClipNest/tools")]
        .into_iter().find(|d|d.join("yt-dlp.exe").is_file())
        .ok_or("ClipNest tools were not found. Open ClipNest Desktop and use Install tools once, then retry.".into())
}
fn executable(dir:&Path,name:&str)->Result<PathBuf,String>{let p=dir.join(name);if p.is_file(){Ok(p)}else{Err(format!("ClipNest tool missing: {name}. Open Desktop and repair/install tools."))}}
#[cfg(windows)] fn hide_console(cmd: &mut Command) { use std::os::windows::process::CommandExt; cmd.creation_flags(0x08000000); }
#[cfg(not(windows))] fn hide_console(_cmd: &mut Command) {}
fn run_metadata(yt:&Path,deno:&Path,url:&str)->Result<Value,String>{
    let mut command=Command::new(yt); hide_console(&mut command);
    let out=command.args(["--dump-single-json","--no-warnings","--no-playlist","--skip-download"])
        .arg("--js-runtimes").arg(format!("deno:{}",deno.display())).args(["--remote-components","ejs:github"]).arg(url).output()
        .map_err(|e|format!("Could not start yt-dlp: {e}"))?;
    if !out.status.success(){return Err(String::from_utf8_lossy(&out.stderr).lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));}
    serde_json::from_slice(&out.stdout).map_err(|e|format!("yt-dlp returned invalid metadata: {e}"))
}
fn available_qualities(meta:&Value)->Vec<String>{
    let mut heights=meta.get("formats").and_then(Value::as_array).into_iter().flatten()
        .filter(|f|f.get("vcodec").and_then(Value::as_str).is_some_and(|v|v!="none"))
        .filter_map(|f|f.get("height").and_then(Value::as_u64)).filter(|h|*h>0&&*h<=8640).map(|h|h as u32).collect::<Vec<_>>();
    heights.sort_unstable();heights.dedup();let mut out=vec!["Best".to_string()];out.extend(heights.into_iter().rev().map(|h|format!("{h}p")));out
}
fn preview(w:&Arc<Mutex<io::Stdout>>,id:&Value,tools:&Path,url:&str)->Result<(),String>{
    let meta=run_metadata(&executable(tools,"yt-dlp.exe")?,&executable(tools,"deno.exe")?,url)?;
    let data=json!({"title":meta.get("title").and_then(Value::as_str).unwrap_or("YouTube video"),"channel":meta.get("channel").or_else(||meta.get("uploader")).and_then(Value::as_str).unwrap_or(""),"duration":meta.get("duration").and_then(Value::as_f64),"thumbnail":meta.get("thumbnail").and_then(Value::as_str).unwrap_or(""),"qualities":available_qualities(&meta)});
    send(w,json!({"id":id,"type":"result","ok":true,"data":data})).map_err(|e|format!("Could not send preview: {e}"))
}
fn parse_progress(line:&str)->Option<f64>{let p=line.split('%').next()?.split_whitespace().last()?.parse::<f64>().ok()?;(p.is_finite()&&(0.0..=100.0).contains(&p)).then_some(p)}
fn download(w:&Arc<Mutex<io::Stdout>>,id:&Value,tools:&Path,url:&str,quality:&str)->Result<(),String>{
    let yt=executable(tools,"yt-dlp.exe")?;let ff=executable(tools,"ffmpeg.exe")?;let deno=executable(tools,"deno.exe")?;
    let profile=env::var_os("USERPROFILE").map(PathBuf::from).ok_or("Windows USERPROFILE unavailable; cannot resolve Downloads.")?;
    let folder=profile.join("Downloads");fs::create_dir_all(&folder).map_err(|e|format!("Cannot create Downloads: {e}"))?;
    let template=folder.join("%(title).150B [%(id)s].%(ext)s");let mut cmd=Command::new(yt);hide_console(&mut cmd);
    cmd.args(["--newline","--no-color","--encoding","UTF-8","--continue","--retries","3","--fragment-retries","3","--concurrent-fragments","4","--merge-output-format","mp4"])
        .arg("--ffmpeg-location").arg(ff.parent().unwrap_or(&ff)).arg("--output").arg(template)
        .arg("--js-runtimes").arg(format!("deno:{}",deno.display())).args(["--remote-components","ejs:github","--no-playlist"]);
    if quality.eq_ignore_ascii_case("MP3"){cmd.args(["-f","bestaudio/best","--extract-audio","--audio-format","mp3","--audio-quality","0"]);}
    else if quality.eq_ignore_ascii_case("Best"){cmd.args(["-f","bestvideo+bestaudio/best"]);}
    else{let h=quality.strip_suffix('p').and_then(|v|v.parse::<u32>().ok()).filter(|v|*v>0&&*v<=8640).ok_or("Quality invalid. Preview again and select an available resolution.")?;cmd.arg("-f").arg(format!("bestvideo[height<={h}]+bestaudio/best[height<={h}]"));}
    cmd.args(["--progress-template","download:CLIPNEST_PROGRESS:%(progress._percent_str)s"]).arg("--print").arg("after_move:CLIPNEST_FILE:%(filepath)s").arg(url).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child=cmd.spawn().map_err(|e|format!("Could not start yt-dlp: {e}"))?;let stdout=child.stdout.take().ok_or("yt-dlp stdout unavailable")?;let stderr=child.stderr.take().ok_or("yt-dlp stderr unavailable")?;
    let out_thread=thread::spawn(move||{let mut path=String::new();for l in BufReader::new(stdout).lines().map_while(Result::ok){if let Some(p)=l.strip_prefix("CLIPNEST_FILE:"){path=p.trim().to_string();}}path});
    let we=Arc::clone(w);let ie=id.clone();let progress_thread=thread::spawn(move||{for l in BufReader::new(stderr).lines().map_while(Result::ok){if let Some(p)=l.strip_prefix("CLIPNEST_PROGRESS:").and_then(parse_progress){let _=send(&we,json!({"id":ie,"type":"progress","percent":p}));}}});
    let status=child.wait().map_err(|e|format!("yt-dlp wait failed: {e}"))?;let path=out_thread.join().map_err(|_|"yt-dlp output reader panicked.")?;progress_thread.join().map_err(|_|"yt-dlp progress reader panicked.")?;
    if !status.success(){return Err("yt-dlp failed. Check video availability, network, or repair/update ClipNest tools.".into());}
    if path.is_empty()||!Path::new(&path).is_file(){return Err("yt-dlp exited successfully but no valid output file was confirmed.".into());}
    send(w,json!({"id":id,"type":"result","ok":true,"data":{"file":path,"folder":folder.to_string_lossy(),"format":quality}})).map_err(|e|format!("Could not report completion: {e}"))
}
fn handle(w:&Arc<Mutex<io::Stdout>>,req:Request){
    let id=req.id.unwrap_or(Value::Null);let url=match validate_youtube_url(&req.url){Ok(u)=>u,Err(e)=>{send_error(w,&id,&e);return;}};
    let tools=match tools_directory(){Ok(p)=>p,Err(e)=>{send_error(w,&id,&e);return;}};
    let result=match req.action.as_str(){"preview"=>preview(w,&id,&tools,&url),"download"=>download(w,&id,&tools,&url,req.quality.as_deref().unwrap_or("Best")),_=>Err("Unsupported ClipNest action.".into())};
    if let Err(e)=result{send_error(w,&id,&e);}
}
fn main(){let writer=Arc::new(Mutex::new(io::stdout()));let mut input=io::stdin();loop{let mut len=[0u8;4];match input.read_exact(&mut len){Ok(())=>{},Err(e)if e.kind()==io::ErrorKind::UnexpectedEof=>break,Err(_)=>break}let n=u32::from_le_bytes(len)as usize;if n==0||n>MAX_MESSAGE_BYTES{break}let mut data=vec![0;n];if input.read_exact(&mut data).is_err(){break}match serde_json::from_slice::<Request>(&data){Ok(r)=>handle(&writer,r),Err(e)=>send_error(&writer,&Value::Null,&format!("Invalid request: {e}"))}}}
#[cfg(test)]mod tests{use super::{available_qualities,validate_youtube_url};use serde_json::json;
#[test]fn accepts_only_youtube_hosts(){assert!(validate_youtube_url("https://www.youtube.com/watch?v=x").is_ok());assert!(validate_youtube_url("https://youtu.be/x").is_ok());assert!(validate_youtube_url("https://youtube.com.evil.test/watch?v=x").is_err());assert!(validate_youtube_url("https://example.com/watch?v=x").is_err());}
#[test]fn quality_options_are_actual_unique_heights(){let m=json!({"formats":[{"vcodec":"avc","height":720},{"vcodec":"vp9","height":1080},{"vcodec":"none","height":1440},{"vcodec":"avc","height":720}]});assert_eq!(available_qualities(&m),vec!["Best","1080p","720p"]);}}
