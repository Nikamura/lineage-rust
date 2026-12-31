#[path = "options.rs"]
pub(crate) mod options;
use killer_world::world::Ground;
use crate::characters::{self, CharacterCache, DisplaySettings, Frame};
use crate::loader::{LoadRequest, LoadResult, Shared};
use crate::ui2d::{self, GameUi};
use crate::ui_modern::ModernHud;
use glam::Vec3;
use killer_assets::client::{Client, DatTables};
use killer_assets::scene::actor_lighting::LightMap;
use killer_assets::textures::{BankSource, TextureBank};
use killer_platform::{lost_reads, slices};
use killer_platform::time::{Duration, Instant};
use killer_render::camera::Camera;
use killer_render::renderer::Renderer;
use killer_ui::chat::ChatEntry;
use killer_world::World;
use std::sync::Arc;
use std::task::Poll;

const CARRY_TRACE_EXTENT: f32 = 0.1;

/// `walk_world::solid_floor` for `entity` where it is now. Nothing is looked up until somebody asks.
fn solid_under<'a>(client: &'a mut Client,collision: &'a mut killer_assets::collision::resources::Resources,view: &'a crate::items::GeometryView<'a>,renderer: Option<&'a Renderer>,entity: &killer_world::Entity) -> impl FnMut(f32,f32) -> Option<crate::ground::SolidFloor> + use<'a> {
    let (position,extent)=(entity.position,entity.body());
    let mut views=None;
    move |top,bottom|crate::walk_world::solid_floor(client,collision,views.get_or_insert_with(||crate::items::views(view,renderer,position)),position,extent,top,bottom)
}

#[derive(Default)]
struct Marks {
    state: crate::landmark::LandMark,
    waiting: std::collections::HashMap<crate::landmark::Slot,Mark>,
    active: std::collections::HashMap<crate::landmark::Slot,killer_render::renderer::EffectId>,
    loose: Vec<(killer_render::renderer::EffectId,f32)>,
    spans: std::collections::HashMap<&'static str,f32>,
}

/// A mark on the ground whose effect is still being read.
struct Mark {
    class: &'static str,
    location: Vec3,
    rotation: [i32;3],
    since: Instant,
}

/// Radians per second that holding Q or E turns the camera.
const TURN_SPEED: f32 = 2.0;
/// How often people behind the camera are loaded, and how many at once, while nobody in view is waiting.
const UNSEEN_SECONDS: f32 = 0.1;
const UNSEEN_LOOKS: usize = 4;
/// How often the places of the windows are saved.
const WINDOWS_SAVE_SECONDS: f32 = 5.0;

const HELD_TEXT: &str = "The server can't send the map around you right now. It appears as soon as the server does.";
/// How long the first pause before asking again for the player's map is. The next ones grow up to six times that.
const HELD_PAUSE: Duration = Duration::from_secs(10);

/// The map the player is on, which can't be shown yet.
struct Held {
    tile: killer_assets::tiles::TileId,
    /// How often its files were refused. While it is being built there is none.
    tries: u32,
    again: Instant,
}

pub struct Runtime {
    pub client: Client,
    pub audio: crate::audio::Audio,
    audio_frame: Option<crate::audio::AudioFrame>,
    audio_time: f64,
    pub world: World,
    pub ui: GameUi,
    pub orbit: crate::camera::OrbitCamera,
    pub ground: crate::ground::GroundGrid,
    pub trace: crate::trace::TraceMesh,
    tables: Arc<DatTables>,
    cache: CharacterCache,
    items: crate::items::Items,
    fences: crate::server_objects::Fences,
    ferries: crate::ferries::Ferries,
    /// Where a ship has taken me in this picture, before my own steps.
    pub carried_to: Option<Vec3>,
    /// Ships whose files are still being read.
    ship_requests: Vec<(crate::ferries::Request,killer_platform::deferred_io::Ticket,Instant)>,
    sound_bank: crate::world_sound::SoundBank,
    interface_sounds: crate::interface_sounds::InterfaceSounds,
    shakes: killer_world::camera_shake::ShakeSet,
    fade: killer_world::screen_fade::ScreenFade,
    fade_shown: bool,
    effects: crate::pawn_effects::Effects,
    flying_classes: std::collections::HashMap<String,bool>,
    abnormal: crate::abnormal_host::AbnormalStates,
    shared: Shared,
    walk_warned: std::collections::HashSet<String>,
    walk_state: crate::walk_world::WalkState,
    marks: Marks,
    level: Arc<ue2_level::Level>,
    zones: usize,
    neighbours: crate::tiles::NeighbourSet,
    /// The map the player is on, while the server refuses its files.
    held: Option<Held>,
    /// The server is still to hear where the player stands, once there is ground.
    pub place_owed: bool,
    /// Why the player's map can never be shown.
    pub map_failure: Option<String>,
    /// Nothing is drawn of any map, because the player's came without some of its pictures.
    picture_gone: bool,
    moving_trace: crate::trace::MovingTrace,
    options: killer_assets::options::ClientOptions,
    video: Option<options::Video>,
    labels: Vec<characters::Label>,
    lights: LightMap,
    display: DisplaySettings,
    bank: TextureBank,
    radar_toggle: bool,
    binds: killer_world::engine_input::KeyBinds,
    modern: ModernHud,
    context: egui::Context,
    painter: egui_wgpu::Renderer,
    pub chat: Vec<ChatEntry>,
    /// The page opens the file chooser: the engine runs in a worker, which has no document.
    pub crest_request: Option<killer_assets::crest::CrestKind>,
    pub scale: f32,
    pub layout: Option<crate::mobile::Layout>,
    pub mobile: crate::mobile::Mobile,
    pub joystick: crate::joystick::Joystick,
    joystick_sent: Option<(Instant,(f32,f32))>,
    surface_size: (u32,u32),
    tile: String,
    banks_age: f32,
    zone_music: crate::zone_music::ZoneMusic,
    music_zone: Option<killer_assets::collision::world::MusicZone>,
    music_times: crate::zone_music::MusicTimes,
    fishing_host: crate::fishing_host::FishingHost,
    fishing_target: Option<killer_render::viewport::ViewportTarget>,
    appendix: crate::appendix_effects::AppendixEffects,
    windows_age: f32,
    unseen_age: f32,
    windows_saved: Option<String>,
    console_mark: crate::ui_olympiad::ConsoleMark,
    pub online: bool,
    pub spectating: bool,
    /// Where a viewer has the windows and what they opened.
    pub viewer: crate::viewer::Viewer,
    flags: std::rc::Rc<crate::flag_list::Flags>,
    /// Pixels of the picture for a point of the page. `scale` is less for a viewer with a small picture.
    page_scale: f32,
    /// What the interface wanted done while watching.
    pub withheld: crate::network::Withheld,
    /// A viewer sees the world and its names, and the windows only on request.
    pub show_interface: bool,
    viewer_at: Option<(f32,f32)>,
    /// Seconds until the camera may turn by itself again, after the viewer turned it.
    pub camera_rest: f32,
    camera_turn: f32,
    camera_check: f32,
    director: Option<crate::director::Director>,
    /// The way of the camera from the character watched before to this one.
    flight: Option<crate::flight::Flight>,
    /// What the viewer sees, before the camera shakes.
    shown: Option<crate::flight::Look>,
    pub disconnect_accepted: bool,
    pub leave_requested: bool,
    pub exit_requested: bool,
    pub keyboard_moving: bool,
    /// WASD held in the browser; walks the character like the touch joystick.
    pub walk_keys: crate::camera::Movement,
    keyboard_sent: Option<(Instant,(f32,f32))>,
    /// Q held turns the camera left, E right: -1, 0 or 1.
    pub turn_keys: f32,
    pub cursor: Option<(f32,f32)>,
    pub hovered: Option<(i32,u64)>,
    pub loading_profile: [f64;3],
    pub profile: [f64;4],
    pub profile_frames: u32,
    pub load_worst: f64,
    pub load_total: f64,
    pub loads: u32,
    inflight: crate::character_queue::CharacterQueue,
    item_queue: crate::item_queue::ItemQueue,
    texture_queue: crate::texture_queue::TextureQueue,
    grass_queue: crate::grass_queue::GrassQueue,
    pub tile_work: crate::tile_work::TileWork,
    collision_ahead: killer_assets::collision::ahead::Ahead,
}

/// The meshes of the radar with their pictures.
pub fn radar_meshes(client: &mut Client) -> (Vec<(killer_render::radar::RadarMesh,killer_assets::characters::CharacterMesh)>,TextureBank) {
    let meshes=killer_render::radar::load_meshes(client);
    let mut bank=TextureBank::new();
    for path in meshes.iter().flat_map(|(_,mesh)|&mesh.sections).flat_map(|section|section.material.texture_paths()) {bank.texture(client.catalog(),path);}
    if meshes.len()<killer_render::radar::RadarMesh::ALL.len() && !killer_platform::deferred_io::blocked() {log::warn!("radar: {} de {} malhas LineageDecos carregadas",meshes.len(),killer_render::radar::RadarMesh::ALL.len());}
    (meshes,bank)
}

/// The map the player arrives on.
pub struct Map {
    pub level: Arc<ue2_level::Level>,
    pub lights: LightMap,
    pub zones: usize,
    pub ground: crate::ground::GroundGrid,
    pub trace: crate::trace::TraceMesh,
    /// `None` when it still has to be read.
    pub collision: Option<killer_assets::collision::resources::PreparedTile>,
}

/// What the page says about the picture and the player.
#[derive(Clone, Copy)]
pub struct Page {
    pub format: wgpu::TextureFormat,
    pub size: (u32,u32),
    pub scale: f32,
    pub spawn: Option<(Vec3,i32)>,
    pub crowd: (usize,bool),
    pub layout: Option<crate::mobile::Layout>,
}

impl Runtime {
    pub fn set_flags(&mut self,flags: std::rc::Rc<crate::flag_list::Flags>) {
        if let Some(sheet)=flags.sheet() {self.bank.insert_shared(crate::flags::SHEET,sheet);}
        self.flags=flags;
    }

    pub fn wants_public(&self) -> bool {self.display.wants_public()}

    pub async fn new(mut client: Client, map: Map, device: wgpu::Device, page: Page, tables: Arc<DatTables>) -> Result<Self, String> {
        let Map {level,lights,zones,ground,trace,collision}=map;
        let Page {format,size,scale,spawn,crowd,layout}=page;
        let started = Instant::now();
        client.fetch_system_files(&["user.ini","option.ini","l2.ini","alaudio.int"]).await;
        let user = killer_ui::ini::parse_ini(&client.read_system_text("user.ini").map_err(|e| e.to_string())?);
        let option = killer_ui::ini::parse_ini(&client.read_system_text("option.ini").map_err(|e| e.to_string())?);
        let system = killer_ui::ini::parse_ini(&client.read_system_text("l2.ini").map_err(|e| e.to_string())?);
        let alaudio=killer_ui::ini::parse_ini(&client.read_system_text("alaudio.int").map_err(|e|e.to_string())?);
        let sound_config=crate::world_sound::SoundConfig::read(&alaudio);
        let mut audio=crate::audio::Audio::new(crate::audio::InitConfig::read(&crate::audio::config::AudioIni {option:&option,alaudio:&alaudio}),system.int("ALAudio.ALAudioSubsystem","Channels").unwrap_or(0));
        audio.set_muted(options::muted(&option));
        if let Err(error)=crate::audio::spatial_state::Config::read(&system).and_then(|config|audio.configure_spatial(config)) {log::warn!("áudio espacial: {error}");}
        let display = DisplaySettings::from_ini(&system, &option);
        let (anchor,heading) = spawn.unwrap_or((Vec3::new(83400.0,148000.0,-3400.0),16384));
        let orbit = crate::camera::OrbitCamera::behind(anchor,heading,crate::camera::CameraSettings::from_ini(&user));
        let binds = killer_world::engine_input::KeyBinds::from_ini(|name| user.get(killer_world::engine_input::INPUT_SECTION,name));
        let mut world = if spawn.is_some() {World::default()} else {characters::demo_world(anchor,heading,crowd.0)};
        characters::demo_npcs_of(&mut world,|id|tables.npcgrp.get(id).is_some());
        if crowd.1 {characters::vary_demo_crowd(&mut world,&tables);}
        let setup_ms = started.elapsed().as_secs_f64()*1000.0;
        slices::breathe().await;
        if let Some(me) = world.me.as_mut() { ground.place(me); }
        if layout.is_some() && spawn.is_none() {
            crate::ui_keys::demo_fill(&mut world);
            crate::mobile::demo_shots(&mut world);
        }
        let scale = layout.map_or(scale, |l| l.scale(None,None));
        let mut ui = GameUi::load_in_slices(&mut client, ((size.0 as f32 / scale) as i32,(size.1 as f32 / scale) as i32), layout.is_some()).await.map_err(|e| e.to_string())?;
        ui.keys.option.game_page.offer_flags();
        let ui_ms = started.elapsed().as_secs_f64()*1000.0;
        slices::breathe().await;
        ui.set_tab_names(&tables);
        let mut modern = ModernHud::default();
        modern.configure(if killer_platform::hud_preferences().contains("modern=") {None}else{Some("classic")});
        modern.sync(&mut ui);
        let options=killer_assets::options::ClientOptions::load(&mut client).map_err(|e|e.to_string())?;
        slices::breathe().await;
        let neighbours=crate::tiles::NeighbourSet::new(killer_assets::tiles::TileId::of(anchor.x,anchor.y),level.clone());
        let mut shared=Shared::default();
        let music_times=client.read_system_text("alaudio.int").map(|text|{let ini=killer_ui::ini::parse_ini(&text);crate::zone_music::MusicTimes::read(|section,key|ini.get(section,key).map(str::to_owned))}).unwrap_or_default();
        match collision {
            Some(collision)=>shared.collision.install(&level,collision),
            None=>if let Err(error)=shared.collision.tile(&mut client,&killer_assets::tiles::tile_name(anchor.x,anchor.y),&level) {log::warn!("colisão do tile: {error}");}
        }
        slices::breathe().await;
        // The player's first frame looks at these.
        let mut walk_state=crate::walk_world::WalkState::default();
        let field=client.read_later(|client|killer_assets::scene::decoration_points(client,&level,&options)).await;
        walk_state.know_grass(&level,&options,field);
        let view=killer_assets::collision::world::View {name:killer_assets::tiles::tile_name(anchor.x,anchor.y),level:level.clone(),poses:Default::default()};
        killer_assets::collision::ahead::arrive(&mut client,&mut shared.collision,&[view],anchor).await;
        slices::breathe().await;
        // The first effect must not wait for the scripts, and this reads all it needs of them.
        if let Err(error)=client.trailer_class(crate::landmark::MARK_CLASS) {log::warn!("scripts dos efeitos: {error}");}
        slices::breathe().await;
        let abnormal=crate::abnormal_host::AbnormalStates::prepared(&mut client);
        slices::breathe().await;
        Ok(Self { layout,mobile:Default::default(),joystick:Default::default(),joystick_sent:None,surface_size:size,client,audio,audio_frame:None,audio_time:0.0,world,ui,orbit,ground,trace,tables,cache:{let mut cache=CharacterCache::default();cache.set_sound_config(sound_config);cache},items:Default::default(),fences:Default::default(),ferries:Default::default(),carried_to:None,ship_requests:Vec::new(),sound_bank:Default::default(),interface_sounds:Default::default(),shakes:Default::default(),fade:Default::default(),fade_shown:false,effects:Default::default(),flying_classes:Default::default(),abnormal,shared,walk_warned:Default::default(),walk_state,marks:Default::default(),level,zones,neighbours,held:None,place_owed:false,map_failure:None,picture_gone:false,moving_trace:Default::default(),options,video:None,labels:Vec::new(),lights,display,
            bank:TextureBank::new(),radar_toggle:false,binds,modern,context:egui::Context::default(),painter:egui_wgpu::Renderer::new(&device,format,Default::default()),chat:Vec::new(),crest_request:None,scale,page_scale:scale,withheld:Default::default(),viewer:Default::default(),flags:Default::default(),tile:killer_assets::tiles::tile_name(anchor.x,anchor.y),online:spawn.is_some(),spectating:false,show_interface:false,viewer_at:None,camera_rest:0.0,camera_turn:0.0,camera_check:0.0,director:None,flight:None,shown:None,disconnect_accepted:false,leave_requested:false,exit_requested:false,keyboard_moving:false,walk_keys:Default::default(),keyboard_sent:None,turn_keys:0.0,cursor:None,hovered:None,loading_profile:[setup_ms,ui_ms-setup_ms,started.elapsed().as_secs_f64()*1000.0-ui_ms],profile:[0.0;4],profile_frames:0,load_worst:0.0,load_total:0.0,loads:0,inflight:Default::default(),item_queue:Default::default(),texture_queue:Default::default(),grass_queue:Default::default(),tile_work:Default::default(),collision_ahead:Default::default(),banks_age:0.0,zone_music:Default::default(),music_zone:None,music_times,fishing_host:Default::default(),fishing_target:None,appendix:Default::default(),windows_age:0.0,unseen_age:0.0,windows_saved:None,console_mark:Default::default() })
    }

    pub fn ground_diagnostic(&self) -> Option<serde_json::Value> {
        let me=self.world.me.as_ref()?;
        let grid=self.neighbours.ground_at(me.position,&self.ground);
        let feet=me.position.z-me.collision_height;
        let below=feet-crate::ground::ENGINE_PLACE_BELOW-me.collision_height;
        let above=feet+crate::ground::ENGINE_PLACE_ABOVE;
        let floor=grid.placement_floor(me.position.x,me.position.y,feet,me.collision_height).into_iter()
            .chain(self.moving_trace.ground_at(me.position.x,me.position.y,above,below)).max_by(f32::total_cmp);
        Some(serde_json::json!({
            "tile":killer_assets::tiles::tile_name(me.position.x,me.position.y),
            "position":me.position.to_array(),"feet":feet,"floor":floor,
            "triangles":grid.triangle_count(),
            "loaded":self.neighbours.is_loaded(killer_assets::tiles::TileId::of(me.position.x,me.position.y)),
        }))
    }

    pub fn apply(&mut self,event: &killer_world::session::SessionEvent,renderer: &mut Renderer) -> Result<(),String> {
        let entering=self.world.me.is_none() && matches!(event,killer_world::session::SessionEvent::UserInfo(_));
        let placed_from=match event {
            killer_world::session::SessionEvent::World(event)=>event.placed_object().and_then(|id|self.world.entity(id)).map(|entity|entity.position),
            _=>None,
        };
        self.world.apply(event);
        if let killer_world::session::SessionEvent::World(killer_world::WorldEvent::TeleportToLocation(teleport))=event
            && !self.world.teleport_announce
            && let Some(pawn)=self.world.entity_mut(teleport.target_id) {
            pawn.position.z+=pawn.collision_height+crate::input::TELEPORT_RAISE;
        }
        if let killer_world::session::SessionEvent::Unknown {opcode,size}=event
            && let Some(notice)=crate::input::npc_window_notice(*opcode,*size) {
            self.push_chat(ui2d::chat_entry(&notice));
        }
        if let killer_world::session::SessionEvent::World(killer_world::WorldEvent::ShopPreviewInfo(info))=event {
            self.world.apply_shop_preview_info(info,|id|u32::try_from(id).ok().and_then(|id|self.tables.armorgrp.get(&id)).map(|armor|armor.body_part));
        }
        if matches!(event,killer_world::session::SessionEvent::UserInfo(_))
            && let Some(me)=self.world.me.as_mut().filter(|me|!self.picture_gone && self.neighbours.covers(me.position)) {
            let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
            let solid=solid_under(&mut self.client,&mut self.shared.collision,&view,Some(renderer),me);
            let ground=self.neighbours.ground_at(me.position,&self.ground);
            let stood=if self.walk_state.is_swimming(me.object_id) {ground.unbury_with(me,0.0,solid)} else {ground.settle_with(me,0.0,solid)};
            self.walk_state.stood(me.object_id,stood,!self.spectating);
        }
        if let killer_world::session::SessionEvent::World(event)=event {
            let carried=match event.placed_object().and_then(|id|self.world.entity(id)).map(|entity|entity.position).zip(placed_from) {
                Some((position,from)) if from!=position && event.is_about_a_present_object(true)=>{
                    let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
                    let views=crate::items::views(&view,Some(renderer),position);
                    match crate::walk_world::camera_hit(&mut self.client,&mut self.shared.collision,&views,&[],from,position,CARRY_TRACE_EXTENT) {
                        Ok(Some(_))=>killer_world::movement::planar_distance(from,position),
                        _=>0.0,
                    }
                }
                _=>0.0,
            };
            if let Some(object_id)=event.placed_object()
                && let ground_under=self.world.ground_under(object_id,|at|!self.picture_gone && self.neighbours.covers(at))
                && ground_under!=Ground::Missing
                && let Some(entity)=self.world.entity_mut(object_id) {
                let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
                let solid=solid_under(&mut self.client,&mut self.shared.collision,&view,Some(renderer),entity);
                let ground=self.neighbours.ground_at(entity.position,&self.ground);
                let stood=if !event.is_about_a_present_object(placed_from.is_some()) {ground.place_with(entity,solid)}
                    else if self.walk_state.is_swimming(object_id) {ground.unbury_with(entity,carried,solid)}
                    else if ground_under==Ground::New {ground.place_with(entity,solid)} else {ground.settle_with(entity,carried,solid)};
                self.walk_state.stood(object_id,stood,!self.spectating && self.world.is_me(object_id));
            }
            if self.spectating && let killer_world::WorldEvent::ValidateLocation(at)=event {
                self.recover_height(at.object_id,Vec3::new(at.x as f32,at.y as f32,at.z as f32),renderer);
            }
            let resolved=ui2d::channel_say_text(Some(&self.tables),event);
            self.ui.html_tables=Some(self.tables.clone());
            self.ui.world_event(resolved.as_ref().unwrap_or(event),&self.world);
            self.ui.keys.special_maps.world_event(event,Some(&self.tables),&mut self.ui.desktop);
            match event {
                killer_world::WorldEvent::PledgeCrest(crest)=>{
                    if let Err(error)=self.bank.insert_dds(&ui2d::crest_texture(crest.crest_id),&crest.data) {log::warn!("brasão: {error}");}
                }
                killer_world::WorldEvent::AllianceCrest(crest)=>{
                    if let Err(error)=self.bank.insert_dds(&ui2d::ally_crest_texture(crest.crest_id),&crest.data) {log::warn!("brasão: {error}");}
                }
                killer_world::WorldEvent::DoorInfo(door)=>renderer.door_info(door.object_id,door.door_id),
                killer_world::WorldEvent::DoorStatusUpdate(door)=>renderer.door_status(door.object_id,door.closed,door.damage,door.show_hp),
                killer_world::WorldEvent::EventTrigger(trigger)=>{let (id,on)=killer_world::world::event_trigger(trigger);renderer.l2_event_trigger(id,on);}
                killer_world::WorldEvent::SystemMessage(message) if ui2d::is_notice(&self.tables,message)=>self.world.dialogs.push(killer_world::Dialog::Notice(message.clone())),
                _=>{},
            }
            self.ui.shop_event(event,Some(&self.tables));
            self.ui.private_shop_event(event,Some(&self.tables));
            self.ui.multisell_event(event,&self.world,Some(&self.tables));
            self.ui.manor_event(event,Some(&self.tables));
            self.ui.hero_event(event,&self.world);
            self.ui.empower_event(event);
            self.ui.observer_event(event);
            self.ui.calc_event(event);
            self.ui.gm_event_world(event);
            self.ui.gm_inventory_event(event,Some(&self.tables));
            self.ui.gm_status_event(event,&self.world);
            self.ui.gm_skills_event(event,Some(&self.tables));
            self.ui.gm_quest_event(event,Some(&self.tables));
            self.ui.gm_clan_event(event);
            self.ui.broadcast_event(event,Some(&self.tables),self.world.target);
            self.ui.cast_event(event,&self.world,Some(&self.tables));
            self.ui.olympiad_event(event,&self.world,Some(&self.tables));
            self.ui.quest_info_event(event,Some(&self.tables));
            self.ui.petition_event(event);
            self.ui.snoop_event(event);
            self.ui.train_event(event,&self.world,Some(&self.tables));
            self.ui.henna_event(event,Some(&self.tables));
            self.ui.macros_event(event,&self.world);
            self.ui.trade_event(event,&self.world,Some(&self.tables));
            if let killer_world::WorldEvent::NpcHtmlMessage(html)=event {self.ui.open_npc_html_with(html,Some(self.tables.as_ref()));}
            let mut sound=None;
            if let killer_world::WorldEvent::SystemMessage(message)=event && !ui2d::is_notice(&self.tables,message) {sound=ui2d::system_sound(&self.tables,message);}
            let notice_line=killer_world::notice_of(event).and_then(|notice|match notice.color {
                None=>{
                    let message=l2_net::game::SystemMessage {id:notice.id,args:Vec::new()};
                    if ui2d::is_notice(&self.tables,&message) {self.world.dialogs.push(killer_world::Dialog::Notice(message.clone()));}
                    else {sound=ui2d::system_sound(&self.tables,&message);}
                    ui2d::system_line(&self.tables,&message)
                }
                Some(color)=>{
                    let mut line=killer_world::ChatLine::new(killer_world::chat::CHAT_SYSTEM,String::new(),ui2d::system_text(Some(&self.tables),notice.id as u32,&[]));
                    line.color=Some(color);
                    Some(line)
                }
            });
            let line=match event {
                killer_world::WorldEvent::SystemMessage(message)=>ui2d::system_line(&self.tables,message),
                killer_world::WorldEvent::Say2(message)=>ui2d::say_line(&self.tables,message),
                killer_world::WorldEvent::NpcSay(say)=>ui2d::npc_say_line(&self.tables,say),
                _=>notice_line.or_else(||killer_world::ChatLine::from_event(event)),
            };
            if let Some(line)=line {
                let mut to_channel=false;
                if let killer_world::WorldEvent::Say2(message)=event {
                    self.world.receive_speech(message.object_id,message.kind,&line.text);
                    to_channel=matches!(message.kind,killer_ui::command_channel::SAY_ALL_MEMBERS|killer_ui::command_channel::SAY_LEADER|killer_ui::party_room::SAY_PARTY_ROOM);
                }
                if let killer_world::WorldEvent::NpcSay(say)=event {self.world.receive_speech(say.object_id,line.kind,&line.text);}
                if matches!(event,killer_world::WorldEvent::Say2(_)|killer_world::WorldEvent::NpcSay(_)) && line.kind==2 {self.ui.chat.tells.add(&line.sender);}
                if !to_channel && let Some(line)=self.ui.route_system_line(line) {self.push_chat(ui2d::chat_entry(&line));}
            }
            if let Some(name)=sound {self.interface_sound(&name);}
            if self.chat.len()>killer_world::chat::CHAT_HISTORY {self.chat.remove(0);}
        }
        self.follow_tile(renderer,entering)?;
        Ok(())
    }

    fn follow_tile(&mut self,renderer: &mut Renderer,entering: bool) -> Result<(),String> {
        if let Some((position,heading))=self.world.me.as_ref().map(|me|(me.position,me.heading)) {
            let tile=killer_assets::tiles::tile_name(position.x,position.y);
            let id=killer_assets::tiles::TileId::of(position.x,position.y);
            if self.covers(position) {self.stand();}
            else if !self.waits_for(id) {
                // The memory may not be enough for a tile that is being built and this one.
                self.restart_tile(renderer);
                let (lost,all)=(lost_reads::count(),lost_reads::count_all());
                let read=self.read_map(&tile);
                // What is on the screen stays until there is something whole to show.
                if lost_reads::count()!=lost || (read.is_err() && lost_reads::count_all()!=all) {self.hold(id);self.orbit.follow(position);return Ok(());}
                let (level,options,mut scene)=read?;
                let mut bank=TextureBank::new();
                self.effects.clear(renderer);
                renderer.upload(&scene,&mut BankSource {bank:&mut bank,catalog:self.client.catalog()});
                if let Some(sky)=options.shared_sky.then(||killer_assets::scene::sky::load_shared(&mut self.client,&options)).flatten() {
                    renderer.add_tile("sky",&sky,&mut BankSource {bank:&mut bank,catalog:self.client.catalog()});
                }
                drop(bank);
                scene.lightmaps=Vec::new();
                self.client.catalog().release_files();
                self.picture_gone=lost_reads::count()!=lost;
                if self.picture_gone {renderer.clear();self.hold(id);self.orbit.follow(position);return Ok(());}
                self.lights=LightMap::new(&level,&scene.lights);
                self.level=level;
                self.zones=scene.zones.len();
                self.neighbours=crate::tiles::NeighbourSet::new(killer_assets::tiles::TileId::of(position.x,position.y),self.level.clone());
                self.options=options;
                self.moving_trace=Default::default();
                self.cache=CharacterCache::default();
                self.inflight.clear();
                self.appendix.clear();
                self.trace=crate::trace::TraceMesh::from_scene(&killer_assets::scene::Scene::default());
                self.ground=crate::ground::GroundGrid::build(&scene);
                self.trace=crate::trace::TraceMesh::from_owned_scene(scene);
                self.items.clear();
                self.fences.clear();
                self.ferries.clear();
                self.ship_requests.clear();
                self.clear_marks(renderer);
                self.tile=tile;
                self.place_all();
                let placed=self.world.me.as_ref().map_or(position,|me|me.position);
                self.ui.update_zone(&self.tables,(placed.x,placed.y,placed.z),Instant::now());
                for (&object_id,door) in &self.world.doors {
                    let Some(door_id)=door.info_door_id else {continue;};
                    renderer.door_info(object_id,door_id);
                    if door.status_received {renderer.door_status(object_id,door.closed,door.damage,door.show_hp);}
                }
            }
            let position=self.world.me.as_ref().map_or(position,|me|me.position);
            if entering {self.ui.update_zone(&self.tables,(position.x,position.y,position.z),Instant::now());}
            if entering {self.orbit=crate::camera::OrbitCamera::behind(position,heading,self.orbit.settings);}
            else {self.orbit.follow(position);}
        }
        Ok(())
    }

    /// Reads all that the player's map needs.
    fn read_map(&mut self,tile: &str) -> Result<(Arc<ue2_level::Level>,killer_assets::options::ClientOptions,killer_assets::scene::Scene),String> {
        let loaded=self.client.load_level(tile).map_err(|e|e.to_string())?;
        let options=killer_assets::options::ClientOptions::load(&mut self.client).map_err(|e|e.to_string())?;
        let scene=killer_assets::scene::build_scene_with(&mut self.client,&loaded.level,&options,Default::default());
        let level=Arc::new(loaded.level);
        if let Err(error)=self.shared.collision.tile(&mut self.client,tile,&level) {log::warn!("colisão do tile {tile}: {error}");}
        Ok((level,options,scene))
    }

    fn place_all(&mut self) {
        self.held=None;
        self.world.still=false;
        let me=self.world.me.as_ref().map(|me|me.object_id);
        // Whoever is on another tile waits for that one.
        self.world.people_with_new_ground(|at|self.neighbours.covers(at));
        for entity in self.world.me.iter_mut().chain(self.world.entities.values_mut()).filter(|entity|self.neighbours.covers(entity.position)) {
            let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
            let solid=solid_under(&mut self.client,&mut self.shared.collision,&view,None,entity);
            let stood=self.neighbours.ground_at(entity.position,&self.ground).place_with(entity,solid);
            self.walk_state.stood(entity.object_id,stood,!self.spectating && me==Some(entity.object_id));
        }
        if std::mem::take(&mut self.place_owed) {self.report_place();}
    }

    /// Whoever was on another tile before that one came now gets onto its ground.
    fn put_on_new_ground(&mut self,people: Vec<i32>,renderer: &Renderer) {
        for object_id in people {
            let Some(entity)=self.world.entities.get_mut(&object_id) else {continue;};
            let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
            let solid=solid_under(&mut self.client,&mut self.shared.collision,&view,Some(renderer),entity);
            let ground=self.neighbours.ground_at(entity.position,&self.ground);
            let stood=if self.walk_state.is_swimming(object_id) {ground.unbury_with(entity,0.0,solid)} else {ground.place_with(entity,solid)};
            self.walk_state.stood(object_id,stood,false);
        }
    }

    /// Whoever came here before the ground did now gets onto it.
    fn stand(&mut self) {
        if self.held.is_some() {self.place_all();}
    }

    /// Leaves the picture as it is, because the server refuses files of the map the player is on.
    fn hold(&mut self,tile: killer_assets::tiles::TileId) {
        let tries=self.held.as_ref().filter(|held|held.tile==tile).map_or(0,|held|held.tries)+1;
        if tries==1 {
            // Of this kind, because the chat filter hides ordinary system lines.
            let mut line=ChatEntry::new(killer_ui::color::CHAT_SYSTEM,"",HELD_TEXT);
            line.group=killer_ui::chat::SYSTEM_GROUP_BROADCAST;
            self.push_chat(line);
        }
        log::warn!("the map {} waits: {}",tile.name(),lost_reads::REFUSED);
        self.world.still=true;
        self.held=Some(Held {tile,tries,again:Instant::now()+HELD_PAUSE*tries.min(6)});
        if self.neighbours.reaches(tile) {self.neighbours.postpone(crate::tiles::Job::Load(tile));}
    }

    /// Whether the player's map is better left for later. The work on the tiles brings it without stopping the picture.
    fn waits_for(&mut self,tile: killer_assets::tiles::TileId) -> bool {
        let now=Instant::now();
        if !self.picture_gone && self.neighbours.expects(tile,now) {
            if self.held.as_ref().is_none_or(|held|held.tile!=tile || held.tries==0) {self.hold(tile);}
            return true;
        }
        let refused=self.held.as_ref().filter(|held|held.tile==tile && held.tries>0);
        if let Some(held)=refused {return now<held.again;}
        if self.picture_gone || !self.neighbours.brings(tile) {return false;}
        if self.held.as_ref().is_none_or(|held|held.tile!=tile) {self.held=Some(Held {tile,tries:0,again:now+crate::tiles::COMING});}
        self.world.still=true;
        self.held.as_ref().is_some_and(|held|now<held.again)
    }

    /// A watched character has nobody to report its place to the server, so nothing else would bring it back up after
    /// falling through a gap.
    fn recover_height(&mut self,object_id: i32,server: Vec3,renderer: &Renderer) {
        if self.walk_state.is_swimming(object_id) || self.world.groundless.contains(&object_id) {return;}
        let Some((position,height))=self.world.entity(object_id).map(|entity|(entity.position,entity.collision_height)) else {return;};
        let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
        let views=crate::items::views(&view,Some(renderer),position);
        let floor=|from,to|crate::walk_world::camera_hit(&mut self.client,&mut self.shared.collision,&views,&[],from,to,CARRY_TRACE_EXTENT).ok().flatten().map(|hit|from.z-hit.distance);
        let Some(z)=crate::walk_world::recovered_height(position,height,server,floor) else {return;};
        log::warn!("personagem assistido longe do servidor: z {} -> {z}, servidor {}",position.z,server.z);
        if let Some(entity)=self.world.entity_mut(object_id) {entity.position.z=z;}
        self.walk_state.forget(object_id);
    }

    pub fn teleported(&mut self) {
        let Some(object_id)=self.world.me.as_ref().map(|me|me.object_id) else {return;};
        // Without ground the place isn't final, but the server waits for the other answer.
        if self.held.is_some() {self.place_owed=true;} else {self.report_place();}
        self.ui.keys.send(killer_world::NetCommand::Appearing);
        self.zone_music.reset();
        self.walk_state.forget(object_id);
    }

    fn report_place(&mut self) {
        let Some(me)=&self.world.me else {return;};
        let server=me.position-Vec3::Z*(me.collision_height+crate::input::TELEPORT_RAISE);
        self.ui.keys.send(killer_world::NetCommand::Validate {position:server.to_array().map(|v|v as i32),heading:me.heading});
    }

    fn interface_sound(&mut self,name: &str) {
        self.interface_sounds.play(&mut self.client,&mut self.audio,self.audio_frame,name);
    }

    pub fn resize(&mut self, size: (u32,u32), scale: f32) {
        if let Some(video)=&mut self.video {video.resize(size);}
        self.surface_size = size;
        self.scale = scale;
        self.page_scale = scale;
        self.ui.resized(((size.0 as f32 / scale) as i32,(size.1 as f32 / scale) as i32));
    }

    /// A small picture has a smaller interface.
    fn fit_viewer(&mut self) {
        if !self.show_interface {
            if self.scale!=self.page_scale {self.resize(self.surface_size,self.page_scale);}
            return;
        }
        let (scale,size)=crate::viewer::fit(self.surface_size,self.page_scale);
        if scale==self.scale && size==self.ui.desktop.size {return;}
        self.scale=scale;
        self.ui.resized(size);
    }

    /// From points of the page to those of the interface.
    fn viewer_point(&self,x: f32,y: f32) -> (i32,i32) {
        let ratio=self.page_scale/self.scale;
        ((x*ratio) as i32,(y*ratio) as i32)
    }

    /// Whether what a viewer does with the mouse is meant for the picture instead of a window.
    pub fn viewer_pointer(&mut self,kind: &str,x: f32,y: f32,button: i32) -> bool {
        if !self.show_interface {return true;}
        let (x,y)=self.viewer_point(x,y);
        self.viewer.pointer(&mut self.ui,kind,x,y,button)
    }

    /// Somebody in the picture whose channel the viewer can switch to, by their name or their body.
    fn channel_at(&mut self,camera: &Camera,pixel: (f32,f32),renderer: &Renderer) -> Option<(i32,u64)> {
        if !self.viewer.knows_channels() {return None;}
        // Nobody is clicked, or lights up, through a window.
        if self.show_interface && crate::viewer::Viewer::covers(&self.ui,pixel.0 as i32,pixel.1 as i32) {return None;}
        let watched=|runtime: &Self,id: i32|runtime.world.entity(id)
            .filter(|entity|matches!(entity.kind,killer_world::EntityKind::Player {..}) && !runtime.world.is_me(id) && runtime.viewer.has_channel(&entity.name))
            .map(|entity|(id,entity.spawned));
        if let Some(found)=characters::label_at(&self.labels,&self.ui.large,pixel).and_then(|id|watched(self,id)) {return Some(found);}
        match self.pick(camera,pixel,renderer,true) {
            Ok(hit)=>hit.and_then(|hit|hit.target).and_then(|target|watched(self,target.object_id)),
            Err(error)=>{log::warn!("who is under the mouse: {error}");None}
        }
    }

    /// Where the mouse of a viewer rests on the picture, in points of the page.
    pub fn viewer_points_at(&mut self,at: Option<(f32,f32)>) {
        self.viewer_at=at;
        self.viewer.hovers=at.is_some();
        if at.is_none() {self.hovered=None;}
    }

    /// A viewer clicked the picture.
    pub fn viewer_click(&mut self,camera: &Camera,(x,y): (f32,f32),renderer: &Renderer) {
        let (x,y)=self.viewer_point(x,y);
        if let Some(name)=self.channel_at(camera,(x as f32,y as f32),renderer).and_then(|(id,_)|self.world.entity(id)).map(|entity|entity.name.clone()) {
            self.viewer.pick(&mut self.ui,name);
        }
    }

    /// Whether a click would switch to somebody.
    pub fn viewer_points_at_somebody(&self) -> bool {
        self.hovered.is_some() || self.show_interface && self.viewer.pointed_member(&self.ui).is_some()
    }

    pub fn viewer_wheel(&mut self,x: i32,y: i32,ticks: f32) -> bool {
        let (x,y)=self.viewer_point(x as f32,y as f32);
        self.show_interface && self.viewer.wheel(&mut self.ui,x,y,ticks)
    }

    pub fn viewer_key(&mut self,vk: u32) {
        if self.show_interface {self.viewer.key(vk);}
    }

    pub fn direct(&mut self,on: bool) {
        if on==self.director.is_some() {return;}
        self.director=on.then(Default::default);
        self.flight=None;
        if !on && let Some(me)=&self.world.me {
            self.orbit=crate::camera::OrbitCamera::behind(me.position,me.heading,self.orbit.settings);
        }
    }

    pub fn begin_game(&mut self) -> Result<(),String> {
        self.audio.stop();
        self.new_interface()?;
        self.new_world();
        Ok(())
    }

    /// Reads much of the client again, which takes longer than a frame may.
    fn new_interface(&mut self) -> Result<(),String> {
        let mut ui=GameUi::load_with_touch(&mut self.client,self.ui.desktop.size,self.layout.is_some()).map_err(|e|e.to_string())?;
        ui.set_tab_names(&self.tables);
        self.modern.sync(&mut ui);
        self.ui=ui;
        Ok(())
    }

    fn new_world(&mut self) {
        if let Some(video)=&mut self.video {video.reset();}
        self.audio_frame=None;
        self.mobile=Default::default();
        self.joystick.reset();
        self.joystick_sent=None;
        self.keyboard_sent=None;
        self.world=Default::default();
        self.chat.clear();
        self.ui.chat.clear_lists();
        self.ui.system_msg.list.clear();
        self.labels.clear();
        self.online=true;
    }

    /// Whether the map around this place is loaded, so that a view may move there as a teleport does.
    pub fn covers(&self,position: Vec3) -> bool {
        !self.picture_gone && self.neighbours.is_loaded(killer_assets::tiles::TileId::of(position.x,position.y))
    }

    /// Gives the stage to the next character a viewer watches. The map, models and textures stay; who is there and what
    /// they do arrives with the new feed, and everything drawn for somebody who is not in it goes at the next frame.
    pub fn recast(&mut self,renderer: &mut Renderer) -> Result<(),String> {
        self.begin_game()?;
        self.effects.clear(renderer);
        self.clear_marks(renderer);
        self.inflight.clear();
        self.walk_state=Default::default();
        self.zone_music.reset();
        self.abnormal.clear();
        self.shakes=Default::default();
        self.fade=Default::default();
        self.hovered=None;
        self.camera_rest=0.0;
        self.flight=None;
        if self.director.is_some() {self.director=Some(Default::default());}
        Ok(())
    }

    /// Whether the camera could fly from here to somebody at this place. The exact end of the way is known only when they
    /// are there, so this takes the shot that a flight begins with.
    pub fn can_fly_to(&mut self,position: Vec3,renderer: &Renderer) -> bool {
        let (Some(from),Some(_))=(self.shown,&self.world.me) else {return false;};
        let mut orbit=crate::camera::OrbitCamera::behind(position,0,self.orbit.settings);
        orbit.yaw=crate::flight::near_side(&from,orbit.target);
        self.way_to(from,orbit,renderer).1.is_some()
    }

    /// As `recast`, for somebody so near that the picture goes on: those who were in it come back, and what they do, the
    /// effects and the sounds don't stop.
    pub fn empty_stage(&mut self) -> Result<killer_world::world::Everybody,String> {
        let before=self.world.take_everybody();
        let spawned=self.world.spawn_sequence;
        // What the viewer did with the windows stays, and a new interface would take longer than a frame.
        self.ui.next_character();
        self.new_world();
        self.world.spawn_sequence=spawned;
        self.hovered=None;
        self.camera_rest=0.0;
        Ok(before)
    }

    /// The people of the next feed are there.
    pub fn take_off(&mut self,renderer: &Renderer) {
        let (Some(from),Some(me))=(self.shown,&self.world.me) else {return;};
        self.orbit.follow(me.position);
        let mut orbit=self.orbit.clone();
        orbit.yaw=crate::flight::near_side(&from,orbit.target);
        let (orbit,flight)=self.way_to(from,orbit,renderer);
        self.orbit=orbit;
        self.camera_turn=0.0;
        self.camera_check=0.5;
        self.flight=flight;
        if let Some(director)=&mut self.director {
            *director=Default::default();
            if self.flight.is_some() {director.expect(self.orbit.yaw);}
        }
    }

    /// Puts the camera where it has room around its target, and looks for a way there. Close to a wall there may be one only
    /// to a place a little aside. Without any the first place counts.
    fn way_to(&mut self,from: crate::flight::Look,orbit: crate::camera::OrbitCamera,renderer: &Renderer) -> (crate::camera::OrbitCamera,Option<crate::flight::Flight>) {
        let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
        let views=crate::items::views(&view,Some(renderer),orbit.target);
        let spawned=self.solid_objects();
        let engine=std::cell::RefCell::new((&mut self.client,&mut self.shared.collision));
        // What can't be answered is in the way.
        let hit=|from: Vec3,to: Vec3,extent: f32| {
            let mut guard=engine.borrow_mut();
            let (client,resources)=&mut *guard;
            crate::walk_world::camera_hit(client,resources,&views,&spawned,from,to,extent)
        };
        let loaded=|at: Vec3|self.neighbours.is_loaded(killer_assets::tiles::TileId::of(at.x,at.y));
        let mut first=None;
        for aside in [0.0,0.9,-0.9] {
            let mut orbit=orbit.clone();
            orbit.yaw+=aside;
            orbit.collide(|from,to|hit(from,to,0.1).ok().flatten());
            if let Some(turn)=orbit.clearer_turn(|from,to|hit(from,to,0.1).ok().flatten()) {
                orbit.turn(turn);
                orbit.collide(|from,to|hit(from,to,0.1).ok().flatten());
            }
            let camera=orbit.camera();
            // Terrain stops only what comes from above, so a way has to be clear in both directions.
            let flight=crate::flight::Flight::plan(from,crate::flight::Look {eye:camera.eye,target:camera.target},|a,b,room|
                loaded(b) && matches!(hit(a,b,room),Ok(None)) && matches!(hit(b,a,room),Ok(None)));
            if flight.is_some() {return (orbit,flight);}
            first.get_or_insert(orbit);
        }
        (first.unwrap_or(orbit),None)
    }

    pub fn key_bind(&mut self, vk: u32, pressed: bool) {
        let (commands,action) = if pressed {(self.binds.press(vk),killer_world::engine_input::InputAction::Press)} else {(self.binds.release(vk),killer_world::engine_input::InputAction::Release)};
        self.exec_engine_commands(commands,action,0.0);
    }

    fn exec_engine_commands(&mut self, commands: Vec<String>, action: killer_world::engine_input::InputAction, delta: f32) {
        let has_pawn = self.world.me.is_some();
        for command in commands {
            killer_world::engine_input::exec_radar(&mut self.world.windows.radar,&command,has_pawn);
            self.orbit.exec_input(&command,action,delta);
            let pawn=self.world.me.as_ref().map(|me|(me.heading,0));
            let fired=match self.orbit.exec_pawn_camera(&command,action,0.0,pawn,self.world.camera_fixed) {
                crate::camera::PawnCameraExec::FixedView=>Some(killer_ui::tutorial::EVENT_DEFAULT_CAMERA),
                crate::camera::PawnCameraExec::TurnBack=>Some(killer_ui::tutorial::EVENT_TURN_BACK),
                crate::camera::PawnCameraExec::Ignored=>None,
            };
            if let Some(event)=fired && let Some(command)=self.ui.tutorial.fire(event) {self.ui.keys.send(command);}
            let mut cmd=command.as_str();
            if killer_world::engine_input::parse_command(&mut cmd,"CAMERAMODESELECTINGCANCEL") && self.world.camera_fixed {
                self.world.pending_click_target=None;
            }
        }
    }

    pub fn party_press(&mut self) {
        if let Some(action)=self.ui.take_status_click(&self.world) {self.action(action);}
    }

    pub fn party_assist(&mut self, x: i32, y: i32) {
        let views=ui2d::world_views(&self.world,Some(&self.tables),Instant::now());
        if let Some(action)=self.ui.party_assist_at(x,y,&views) {self.action(action);}
    }

    pub fn connection_lost_text(&self) -> Option<String> {self.tables.systemmsg.get(&0).map(|message|message.text.clone())}

    fn say(&mut self, typed: String) {
        use killer_world::NetCommand;
        let effects=self.ui.chat_line(&typed,&self.world);
        for effect in effects {
            match effect {
                killer_ui::chat_line::LineEffect::Chat {kind,text,target}=>self.ui.keys.send(NetCommand::Say {text,kind,target}),
                killer_ui::chat_line::LineEffect::Command(line)=>self.ui.keys.chat_command(&self.world,&line),
                killer_ui::chat_line::LineEffect::StoreSearch(word)=>self.world.search_stores(&word),
                killer_ui::chat_line::LineEffect::Builder(command)=>self.ui.keys.send(NetCommand::BypassBuildCmd {command}),
                killer_ui::chat_line::LineEffect::Console(command)=>{
                    if !self.ui.chat.capture.exec(&command) {log::info!("console: {command}");}
                }
                killer_ui::chat_line::LineEffect::Text(text)=>{
                    let mut line=killer_world::ChatLine::new(killer_world::chat::CHAT_SYSTEM,String::new(),text);
                    line.color=Some(killer_ui::chat_line::CONSOLE_TEXT_COLOR);
                    self.push_chat(ui2d::chat_entry(&line));
                }
                killer_ui::chat_line::LineEffect::System(id)=>self.ui.keys.chat_system(id),
            }
        }
    }

    fn push_chat(&mut self, entry: ChatEntry) {
        let shown=self.ui.chat.shows_in(self.ui.chat.active_tab,&entry);
        self.ui.chat.capture.message(&entry.line(),shown);
        self.ui.chat.ingest(&entry);
        self.ui.system_msg.ingest(&entry);
        self.chat.push(entry);
    }

    pub fn action(&mut self, action: ui2d::KeyAction) {
        use killer_world::NetCommand;
        let command=match action {
            ui2d::KeyAction::Say(text)=>{
                if !self.online {self.push_chat(ChatEntry::new(0,"Local preview",text));return;}
                self.say(text);
                None
            }
            ui2d::KeyAction::Bypass(command) if !self.online && self.layout.is_some() && crate::mobile::demo_board(&mut self.ui,&command) => None,
            ui2d::KeyAction::Bypass(command)=>Some(NetCommand::Bypass {command}),
            ui2d::KeyAction::LinkHtml(link)=>Some(NetCommand::LinkHtml {link}),
            ui2d::KeyAction::Dialog(ui2d::DialogAnswer::Disconnected,accept)=>{self.disconnect_accepted|=accept;None}
            ui2d::KeyAction::Dialog(answer,accept)=>{
                if let ui2d::DialogAnswer::SystemMenu {restart}=answer && accept {
                    if !restart {self.leave_requested=true;return;}
                    self.ui.system_menu_restart();
                }
                let command=ui2d::dialog_command(answer,accept);
                if let Some(name)=command.as_ref().and_then(crate::input::confirm_sound) {self.interface_sound(name);}
                command
            }
            ui2d::KeyAction::RestartPoint(point)=>Some(NetCommand::RestartPoint {point}),
            ui2d::KeyAction::Select(object_id)=>crate::input::target_action(&mut self.world,object_id,self.ui.keys.ctrl,self.ui.keys.shift),
            ui2d::KeyAction::Assist(member)=>{
                let target=self.world.entity(member).and_then(|entity|entity.target)
                    .filter(|target|self.world.entity(*target).is_some() || self.world.static_target(*target).is_some());
                target.zip(self.world.me.as_ref()).map(|(object_id,me)|NetCommand::Action {object_id,origin:me.position.to_array().map(|v|v as i32),shift:self.ui.keys.shift})
            }
            ui2d::KeyAction::Ignored | ui2d::KeyAction::Consumed=>None,
        };
        if let Some(command)=command {self.ui.keys.send(command);}
    }

    pub fn click(&mut self, camera: &Camera, pixel: (f32,f32), renderer: &Renderer) -> Result<(),String> {
        if self.world.me.is_none() {return Ok(());}
        if let Some(id)=characters::label_at(&self.labels,&self.ui.large,pixel) {
            self.action(ui2d::KeyAction::Select(id));
            return Ok(());
        }
        let (ctrl,shift)=(self.ui.keys.ctrl,self.ui.keys.shift);
        let swimming=self.world.me.as_ref().is_some_and(|me|self.walk_state.is_swimming(me.object_id));
        let Some(hit)=self.pick(camera,pixel,renderer,swimming)? else {return Ok(());};
        if self.options.l2_mark==2 {
            let life=self.mark_life(crate::landmark::MARK_CLASS);
            self.marks.state.add(hit.hit.position,hit.hit.normal,hit.surface,life,crate::landmark::sine());
        }
        if let Some(target)=hit.target {
            if (self.world.entity(target.object_id).is_some_and(|entity|entity.spawned==target.spawned) || self.world.static_target(target.object_id).is_some())
                && let Some(command)=crate::input::target_action(&mut self.world,target.object_id,ctrl,shift) {
                self.ui.keys.send(command);
                self.marks.state.delete(false);
            }
            return Ok(());
        }
        if self.held.is_some() || !crate::input::ground_click_allowed(&self.world,self.keyboard_moving,shift) {return Ok(());}
        if let Some(me)=self.world.me.as_ref() {
            let target=hit.hit.position.to_array().map(|v|v as i32);
            let command=killer_world::NetCommand::MoveTo {target,origin:me.position.to_array().map(|v|v as i32)};
            let command=self.around_ships(command,false,renderer);
            self.world.walk_ahead(Vec3::new(target[0] as f32,target[1] as f32,target[2] as f32));
            if let Some(command)=command {self.ui.keys.send(command);}
            if let Some(command)=self.ui.tutorial.fire(killer_ui::tutorial::EVENT_MOVE) {self.ui.keys.send(command);}
        }
        Ok(())
    }

    /// What the server put into the world for somebody to bump into or stand on.
    fn solid_objects(&self) -> Vec<killer_assets::collision::world::Spawned> {
        let mut solid=self.fences.colliders(&self.world);
        solid.extend(self.ferries.colliders(&self.world));
        solid
    }

    fn around_ships(&mut self,command: killer_world::NetCommand,keys: bool,renderer: &Renderer) -> Option<killer_world::NetCommand> {
        if self.world.vehicles.is_empty() {return Some(command);}
        let origin=self.world.me.as_ref().map_or(Vec3::ZERO,|me|me.position);
        let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
        let (views,spawned)=(crate::items::views(&view,Some(renderer),origin),self.solid_objects());
        let (client,resources)=(&mut self.client,&mut self.shared.collision);
        self.ferries.move_command(&self.world,command,keys,|from,to|crate::walk_world::floor_between(client,resources,&views,&spawned,from,to))
    }

    fn pick(&mut self,camera: &Camera,pixel: (f32,f32),renderer: &Renderer,swimming: bool) -> Result<Option<killer_assets::collision::world::Selection>,String> {
        let size=(self.ui.desktop.size.0 as u32,self.ui.desktop.size.1 as u32);
        let Some((origin,direction))=crate::input::pixel_ray(camera,size,pixel) else {return Ok(None);};
        let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
        let views=crate::items::views(&view,Some(renderer),origin);
        let me=self.world.me.as_ref().map(|me|me.object_id);
        let targets=crate::input::move_click_targets(self.items.targets(&self.world),me,swimming);
        let query=crate::input::pick_query(origin,direction,self.ui.keys.shift);
        let spawned=self.solid_objects();
        let selection=killer_assets::collision::world::trace_targets(&mut self.client,&mut self.shared.collision,&views,query,&targets,&spawned)?;
        Ok(selection.map(|selection|crate::input::bind_server_object(&self.world,selection)))
    }

    pub fn release(&mut self) {
        let dropped=self.layout.zip(self.cursor).and_then(|(l,p)|self.mobile.drop_slot(l,&self.ui,p,self.scale));
        let clicked=self.ui.release_over(&self.world,dropped).and_then(|action|{
            if killer_ui::html::split_message(&action).0.is_some() {
                self.ui.html_confirm(Some(&self.tables),&action,Instant::now());
                return None;
            }
            ui2d::html_action(&action)
        });
        if let Some(text)=self.ui.chat_filter_released()
            && let Err(error)=self.client.write_system_text("chatfilter.ini",&text) {
            self.push_chat(ChatEntry::new(-1,"",format!("Could not save the chat filter: {error}")));
        }
        let menu=self.ui.menu_released(&self.world);
        let warning=self.ui.warning_released();
        let dialog=self.ui.dialog_released();
        if std::mem::take(&mut self.ui.warning_exit) {self.exit_requested=true;}
        let views=ui2d::world_views(&self.world,Some(&self.tables),Instant::now());
        let pet=self.ui.pet_released(&views);
        let restart=self.ui.restart_released(&views);
        let party=self.ui.party_released(&views);
        let board=self.ui.board_released();
        if let Some(action)=warning.or(clicked).or(menu).or(dialog).or(pet).or(restart).or(party).or(board) {self.action(action);}
    }

    fn item_drop(&mut self,item: (i32,i32,i32,String,crate::ui_keys::ItemDropTarget),renderer: &Renderer,camera: &Camera) -> Result<(),String> {
        use crate::ui_keys::ItemDropTarget;
        use killer_world::{NetCommand,ItemDropKind,Dialog};
        let (object_id,item_id,count,name,target)=item;
        let etc=u32::try_from(item_id).ok().and_then(|id|self.tables.etcitemgrp.get(&id));
        let stackable=etc.is_some_and(|etc|etc.stackable!=0) && count>=2;
        let (kind,message_id,count,position)=match target {
            ItemDropTarget::World=>{
                let Some(pixel)=self.cursor else {return Ok(());};
                if self.world.target.is_some_and(|id|self.world.entity(id).is_some_and(|entity|matches!(entity.kind,killer_world::EntityKind::Player { .. }))) {return Ok(());}
                let (message_id,count)=if etc.is_some_and(|etc|etc.family==ui2d::DROP_PLACE_FAMILY) {(ui2d::DROP_PLACE_SYSMSG,None)}
                    else if stackable {(ui2d::DROP_COUNT_SYSMSG,Some(count))} else {(ui2d::DROP_CONFIRM_SYSMSG,None)};
                let Some(hit)=self.pick(camera,pixel,renderer,false)? else {return Ok(());};
                if self.world.inventory.find(object_id).is_none() {return Ok(());}
                (ItemDropKind::Drop,message_id,count,hit.hit.position.to_array().map(|v|v as i32))
            }
            ItemDropTarget::Trash if stackable=>(ItemDropKind::Destroy,ui2d::DESTROY_COUNT_SYSMSG,Some(count),[0;3]),
            ItemDropTarget::Trash=>(ItemDropKind::Destroy,ui2d::DESTROY_CONFIRM_SYSMSG,None,[0;3]),
            ItemDropTarget::Crystallize=>(ItemDropKind::Crystallize,ui2d::CRYSTALLIZE_SYSMSG,None,[0;3]),
            ItemDropTarget::Pet | ItemDropTarget::PetEquipped | ItemDropTarget::FromPet=>{
                let give=target!=ItemDropTarget::FromPet;
                if !stackable {
                    self.ui.keys.send(if give {NetCommand::GiveItemToPet {object_id,count:1}} else {NetCommand::GetItemFromPet {object_id,count:1}});
                    return Ok(());
                }
                (if give {ItemDropKind::GiveToPet}else{ItemDropKind::GetFromPet},if target==ItemDropTarget::PetEquipped {ui2d::PET_EQUIPPED_COUNT_SYSMSG}else{ui2d::PET_MOVE_COUNT_SYSMSG},Some(count),[0;3])
            }
        };
        self.world.dialogs.push(Dialog::DropItem {object_id,name,message_id,count,position,kind});
        Ok(())
    }

    pub fn commands(&mut self,renderer: &mut Renderer,adapter: &wgpu::Adapter,camera: &Camera) -> Vec<killer_world::NetCommand> {
        use crate::ui_keys::UiCommand;
        let mut outgoing=Vec::new();
        for command in self.ui.take_commands() {
            // A viewer hears and reads what the interface has to say. It does nothing for them.
            if self.spectating && !matches!(command,UiCommand::InterfaceSound(_) | UiCommand::InterfaceSoundNamed(_) | UiCommand::SystemMessage(_) | UiCommand::ColoredSystemMessage {..} | UiCommand::Log(_)) {
                if let UiCommand::Net(command)=&command {self.withheld.note(command);} else {self.withheld.note(&command);}
                continue;
            }
            match command {
                UiCommand::Net(killer_world::NetCommand::AutoSoulShot {item_id,enable}) if !self.online && self.layout.is_some()=>{
                    self.world.apply_world(&killer_world::WorldEvent::AutoSoulShot(l2_net::game::AutoSoulShot {values:[item_id,i32::from(enable)]}));
                }
                UiCommand::Net(command) if self.world.still && command.tells_place()=>{},
                UiCommand::Net(command)=>{self.ferries.heed(&command);outgoing.push(command);}
                UiCommand::ServerTransfer {..}=>outgoing.push(killer_world::NetCommand::Logout),
                UiCommand::ReplayRecord(_)=>{},
                UiCommand::DebugCommand {window}=>self.ui.keys.debug_command(window,&mut self.ui.desktop),
                UiCommand::DeleteLandMark=>self.marks.state.delete(false),
                UiCommand::ConfirmDeleteMacro {id,name}=>self.world.dialogs.push(killer_world::Dialog::DeleteMacro {id,name}),
                UiCommand::ConfirmDeleteRecipe {recipe_id,name}=>self.world.dialogs.push(killer_world::Dialog::DeleteRecipe {recipe_id,name}),
                UiCommand::ItemDrop {object_id,item_id,count,name,target}=>{
                    if let Err(error)=self.item_drop((object_id,item_id,count,name,target),renderer,camera) {self.push_chat(ChatEntry::new(-1,"",error));}
                }
                UiCommand::OpenPetNameDialog=>self.world.dialogs.push(killer_world::Dialog::PetName),
                UiCommand::SystemMessage(id)=>self.push_chat(ChatEntry::new(-1,"",ui2d::system_text(Some(&self.tables),id,&[]))),
                UiCommand::ColoredSystemMessage {id,color}=>{
                    let mut line=killer_world::ChatLine::new(killer_world::chat::CHAT_SYSTEM,String::new(),ui2d::system_text(Some(&self.tables),id,&[]));
                    line.color=Some(color);
                    self.push_chat(ui2d::chat_entry(&line));
                }
                UiCommand::ApplyOptions {close}=>if let Err(error)=self.apply_options(renderer,adapter,Some(close)) {self.push_chat(ChatEntry::new(-1,"",format!("Settings: {error}")));},
                UiCommand::OptionResolutionChanged(selection)=>self.option_resolution_changed(selection),
                UiCommand::OptionKeepMinFrameRateChanged=>self.option_min_frame_changed(),
                UiCommand::ToggleMinFrameRate=>if let Err(error)=self.toggle_min_frame(renderer,adapter) {self.push_chat(ChatEntry::new(-1,"",format!("Settings: {error}")));},
                UiCommand::InitializeInterface=>if let Err(error)=crate::ui_initialize_run::initialize(&mut self.ui) {self.push_chat(ChatEntry::new(-1,"",format!("Initialize: {error}")));},
                UiCommand::ToggleHelp {macro_help}=>{
                    let path=if macro_help {crate::ui_help::MACRO_FILE}else{crate::ui_help::HELP_FILE};
                    if let Ok(text)=self.client.read_help_text(path) {{let tables=self.tables.clone();self.ui.help.toggle(&mut self.ui.desktop,&self.ui.small,path,&text,&|marker,id|ui2d::html_marker(Some(&tables),marker,id));}}
                }
                UiCommand::LoadHelp(path)=>if let Ok(text)=self.client.read_help_text(&path) {{let tables=self.tables.clone();self.ui.help.load(&mut self.ui.desktop,&self.ui.small,&text,&|marker,id|ui2d::html_marker(Some(&tables),marker,id));}},
                UiCommand::Log(message)=>log::info!("{message}"),
                UiCommand::WarningMessage {id,numbers}=>{
                    let args: Vec<_>=numbers.into_iter().map(l2_net::game::SystemMessageArg::Number).collect();
                    self.ui.show_warning(&ui2d::system_text(Some(&self.tables),id,&args),false);
                }
                UiCommand::OpenPetition(text)=>{
                    let preset=text.as_deref().map(|text|(text,&self.ui.small));
                    self.ui.keys.petition.open_begin(preset,&mut self.ui.desktop);
                }
                UiCommand::LoadPetitionPage(path)=>if let Ok(text)=self.client.read_help_text(&path) {{let tables=self.tables.clone();self.ui.keys.petition.begin.set_page_with(&text,&self.ui.small,&|marker,id|ui2d::html_marker(Some(&tables),marker,id));}},
                UiCommand::GmEventFile {file,commands}=>if let Ok(text)=self.client.read_system_text(&file) {
                    let ini=killer_ui::ini::parse_ini(&text);
                    if commands {
                        let html=killer_ui::gm_event::command_html(&ini);
                        self.ui.show_html("",&html);
                    } else {
                        let actions=match killer_ui::gm_event::read_options(&ini) {
                            Ok(options)=>self.ui.keys.gm_event.start_race(options),
                            Err(error)=>vec![error],
                        };
                        self.ui.gm_event_actions(actions,&self.world);
                    }
                },
                UiCommand::CrestFile {kind,..}=>self.crest_request=Some(kind),
                UiCommand::InterfaceSound(name)=>self.interface_sound(name),
                UiCommand::InterfaceSoundNamed(name)=>self.interface_sound(&name),
                UiCommand::ScriptChat(typed)=>self.say(typed),
                UiCommand::ScriptTarget(object_id)=>self.action(ui2d::KeyAction::Select(object_id)),
                UiCommand::ScriptCommand(line)=>self.ui.keys.chat_command(&self.world,&line),
            }
        }
        outgoing
    }

    pub fn tick(&mut self, renderer: &mut Renderer, dt: f32, environment: &killer_render::environment::Environment) -> Camera {
        let started=Instant::now();
        renderer.set_no_fractal_anim(self.options.no_fractal_anim);
        renderer.set_projectors(self.options.projectors);
        renderer.set_pawn_shadow(self.options.pawn_shadow,self.options.keep_min_frame_rate);
        self.cache.set_keep_min_frame_rate(self.options.keep_min_frame_rate);
        self.windows_age+=dt;
        if self.windows_age>=WINDOWS_SAVE_SECONDS {
            self.windows_age=0.0;
            self.save_windows_info();
        }
        self.banks_age+=dt;
        if self.banks_age>=30.0 {
            self.banks_age=0.0;
            let dropped=self.bank.trim_over(crate::pawn_effects::BANK_TRIM_BYTES)+self.effects.trim_banks();
            if dropped>0 {log::info!("bancos de textura: {dropped} cópias de CPU soltas");}
        }
        self.advance_neighbours(renderer);
        renderer.set_movers_auto_tick(false);
        let on_deck=self.world.me.as_ref().map(|me|me.position);
        self.world.tick_vehicles(Instant::now());
        self.carried_to=self.world.me.as_ref().map(|me|me.position);
        if let (Some(from),Some(me))=(on_deck,&self.world.me) {self.orbit.carry(from,me.position);}
        self.ferries.sync(&self.world,renderer);
        renderer.tick_movers(dt);
        self.moving_trace.sync(renderer);
        let mut before=self.walk_state.snapshot(&self.world);
        self.world.pawn_clipping=self.display.pawn_clipping;
        self.world.keep_min_frame_rate=self.options.keep_min_frame_rate;
        // The fade forgets everyone at the end. A feed has already shown who is at the destination by then.
        self.world.teleport_fades=!self.spectating;
        let held=self.binds.hold(dt);
        self.exec_engine_commands(held,killer_world::engine_input::InputAction::Hold,dt);
        if self.turn_keys!=0.0 && self.ui.movement_keys_enabled() {
            self.orbit.turn(self.turn_keys*TURN_SPEED*dt);
        }
        self.world.still=self.held.is_some();
        self.world.tick(dt);
        self.stop_at_the_edge();
        // Without the ground everybody would fall.
        if !before.is_empty() && !self.world.still {
            let landing=self.walk_state.sort_out_groundless(&mut self.world,&mut before,|at|self.neighbours.covers(at));
            self.put_on_new_ground(landing,renderer);
            let origin=self.world.me.as_ref().map_or(Vec3::ZERO,|me|me.position);
            let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
            let views=crate::items::views(&view,Some(renderer),origin);
            let spawned=self.solid_objects();
            self.collision_ahead.poll(&mut self.client,&mut self.shared.collision,&views,origin);
            self.music_zone=killer_assets::collision::world::music_volume_at(&mut self.client,&mut self.shared.collision,&views,origin).unwrap_or_else(|error|{if self.walk_warned.insert(error.clone()) {log::warn!("zona de música: {error}");}None});
            let (_,error)=crate::walk_world::walk_entities(&mut self.client,&mut self.shared.collision,&mut self.walk_state,&mut self.world,crate::walk_world::Frame {before:&before,views:&views,spawned:&spawned,dt,options:&self.options});
            let calls=std::mem::take(&mut self.walk_state.calls);
            let (commands,stopped)=crate::walk_world::controller_commands(&mut self.world,&calls);
            if stopped {self.marks.state.delete(false);}
            for command in commands {self.ui.keys.send(command);}
            if !self.spectating {
                let (client,resources)=(&mut self.client,&mut self.shared.collision);
                for command in self.ferries.step(&mut self.world,dt,&crate::walk_world::decks(&views,&spawned),|from,to|crate::walk_world::floor_between(client,resources,&views,&spawned,from,to)) {self.ui.keys.send(command);}
            }
            self.cache.set_foot_volumes(&self.walk_state.foot);
            self.cache.set_swim_ticks(&self.walk_state.swim);
            if let Some(error)=error && self.walk_warned.insert(error.clone()) {log::warn!("física de andar: {error}");}
            self.stop_at_the_edge();
        }
        if let Some(action)=self.ui.tick_dialog(&mut self.world,Some(&self.tables),Instant::now()) {self.action(action);}
        self.ui.tick_tutorial(Instant::now());
        self.ui.tick_edit_boxes(Instant::now());
        self.ui.tick_command_channel(Instant::now());
        self.ui.tick_zone_title(Instant::now());
        if let Some(me) = self.world.me.as_mut() {
            self.orbit.follow(me.position);
        }
        self.orbit.player_tick(dt);
        self.orbit.settings.auto_tracking=self.ui.options.auto_tracking_pawn;
        self.orbit.camera_commands(&mut self.world,dt);
        let origin=self.world.me.as_ref().map_or(Vec3::ZERO,|me|me.position);
        let camera_views={
            let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
            crate::items::views(&view,Some(renderer),origin)
        };
        let extent=if self.orbit.settings.hit_check && !self.orbit.settings.volume_camera {0.1} else {0.0};
        let camera_spawned=self.solid_objects();
        let engine=std::cell::RefCell::new((&mut self.client,&mut self.shared.collision,&mut self.walk_warned));
        let trace=|from,to|{
            let mut guard=engine.borrow_mut();
            let engine=&mut *guard;
            match crate::walk_world::camera_hit(&mut *engine.0,&mut *engine.1,&camera_views,&camera_spawned,from,to,extent) {
                Ok(hit)=>hit,
                Err(error)=>{if engine.2.insert(error.clone()) {log::warn!("colisão da câmera: {error}");}None}
            }
        };
        if self.spectating {self.camera_rest=(self.camera_rest-dt).max(0.0);}
        let directing=self.spectating && self.camera_rest==0.0 && !self.orbit.special.active();
        if let Some(director)=&mut self.director {
            if !directing {director.cut();}
            else if let Some(me)=&self.world.me {
                let focus=self.orbit.target;
                let subject=crate::director::Subject {id:me.object_id,focus,facing:crate::camera::ue_angle(me.heading as f32),moving:me.dest.is_some(),dead:me.dead};
                let foe=self.world.target.or(me.target).filter(|&id|id!=me.object_id).and_then(|id|self.world.find(id))
                    .map(|foe|crate::director::Foe {id:foe.object_id,focus:foe.position+(focus-me.position),radius:foe.collision_radius,dead:foe.dead});
                let room=|from:Vec3,to:Vec3|trace(from,to).map_or(from.distance(to),|hit|hit.distance);
                let view=director.update(dt,&subject,foe.as_ref(),self.orbit.distance,room);
                self.orbit.direct(view.focus,view.yaw,view.pitch,view.distance);
            }
        }
        self.orbit.collide(trace);
        if self.spectating && self.director.is_none() {
            self.camera_check-=dt;
            if self.camera_rest>0.0 {self.camera_turn=0.0;}
            else if self.camera_check<=0.0 && self.camera_turn.abs()<0.05 {
                self.camera_check=0.5;
                self.camera_turn=self.orbit.clearer_turn(trace).unwrap_or(0.0);
            }
            let step=self.camera_turn*(dt*3.0).min(1.0);
            self.camera_turn-=step;
            self.orbit.turn(step);
        }
        let mut unshaken = self.orbit.camera();
        if self.camera_rest>0.0 || self.turn_keys!=0.0 || !self.spectating {self.flight=None;}
        if let Some(flight)=&mut self.flight {
            let before=self.shown.map_or(unshaken.eye,|shown|shown.eye);
            let next=flight.step(dt,crate::flight::Look {eye:unshaken.eye,target:unshaken.target})
                .filter(|next|before.distance(next.eye)<1.0 || (trace(before,next.eye).is_none() && trace(next.eye,before).is_none()));
            match next {
                Some(next)=>(unshaken.eye,unshaken.target)=(next.eye,next.target),
                None=>self.flight=None,
            }
        }
        if self.flight.is_none() && let Some(director)=&mut self.director {director.arrived();}
        self.shown=Some(crate::flight::Look {eye:unshaken.eye,target:unshaken.target});
        self.shakes.measure(dt);
        for quake in self.world.effects.take_earthquakes() {
            let (shake,sound)=killer_world::camera_shake::earthquake([quake.x,quake.y,quake.z],quake.intensity,quake.duration);
            self.shakes.add(&shake,unshaken.eye.to_array());
            if let Some(me)=self.world.me.as_ref() {
                self.cache.push_sound_plan(crate::world_sound::SoundPlan {actor:me.object_id,name:sound.to_owned(),position:unshaken.eye,volume:killer_world::camera_shake::EARTHQUAKE_SOUND_VOLUME*crate::world_sound::VOLUME_SCALE,radius:killer_world::camera_shake::EARTHQUAKE_SOUND_RADIUS,skip_if_playing:false});
            }
        }
        for item_id in self.world.effects.take_equip_sounds() {
            if let Some(name)=self.tables.equip_sound(item_id).map(str::to_owned) {self.interface_sound(&name);}
        }
        for sound in self.world.effects.take_sounds() {
            if (sound.kind==1 || sound.kind==2) && !sound.sound_file.is_empty() && self.world.me.is_some() {
                let delay=(sound.delay/1000) as f32;
                if sound.kind==1 {self.zone_music.request_server_music(&sound.sound_file,delay);} else {self.zone_music.request_server_voice(&sound.sound_file,delay,true);}
                continue;
            }
            if sound.kind==0 && !sound.sound_file.is_empty() && let Some(me)=self.world.me.as_ref() {
                self.cache.push_sound_plan(crate::world_sound::SoundPlan {actor:me.object_id,name:sound.sound_file,position:me.position,volume:1.0,radius:crate::world_sound::DEFAULT_RADIUS,skip_if_playing:false});
            }
        }
        for plan in self.cache.take_view_shakes() {
            self.shakes.add_notify(&plan.notify,plan.location.to_array(),unshaken.eye.to_array(),plan.randoms);
            if let Some(range)=plan.smoke {renderer.l2_event_smoke(plan.location.to_array(),range);}
        }
        for shake in self.cache.take_explosion_shakes() {self.shakes.add(&shake,unshaken.eye.to_array());}
        for (location,radius) in self.cache.take_event_smokes() {renderer.l2_event_smoke(location.to_array(),radius);}
        self.shakes.update(dt);
        for fade in self.cache.take_screen_fades() {self.fade.blink(fade.fade_out_duration,fade.fade_out_color,fade.fade_in_duration,fade.black_out_duration);}
        if std::mem::take(&mut self.world.observer.fade_out_pending) {
            self.fade.fade_out(killer_world::observer::FADE_MS,killer_world::observer::FADE_COLOR,killer_world::observer::TELEPORT_FADE_ID);
        }
        if std::mem::take(&mut self.world.observer.camera_default_pending) {self.orbit.observer_default_camera();}
        for op in std::mem::take(&mut self.ui.keys.olympiad.mark_ops) {self.console_mark.apply(op,&mut self.options.l2_mark);}
        for on in std::mem::take(&mut self.ui.keys.broadcast.controller) {self.world.observer.ctrl_broadcast=on;}
        for op in std::mem::take(&mut self.ui.keys.broadcast.canvas_ops).into_iter().chain(std::mem::take(&mut self.ui.keys.olympiad.canvas_ops)) {self.world.appendix.canvas_apply(op);}
        for op in std::mem::take(&mut self.ui.keys.broadcast.marks) {self.world.apply_appendix(op);}
        if let Some(done)=self.fade.update(dt) && done.id==killer_world::observer::TELEPORT_FADE_ID {
            if self.world.observer_fade_done() {
                let announce=std::mem::take(&mut self.world.teleport_announce);
                if announce && let Some(me)=self.world.me.as_mut().filter(|me|!self.picture_gone && self.neighbours.covers(me.position)) {
                    let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
                    let solid=solid_under(&mut self.client,&mut self.shared.collision,&view,Some(renderer),me);
                    self.neighbours.ground_at(me.position,&self.ground).place_with(me,solid);
                }
                if let Err(error)=self.follow_tile(renderer,false) {self.no_map(error);}
                if announce {self.teleported();}
            }
            self.fade.fade_in(killer_world::observer::FADE_MS,0);
        }
        if self.fade.active() || self.fade_shown {
            let (scale,fog)=self.fade.flash();
            renderer.set_flash(scale,fog);
            self.fade_shown=self.fade.active();
        }
        let camera = crate::camera::apply_shake(unshaken,self.shakes.rotation_offset());
        self.audio_time+=f64::from(dt);
        self.audio_frame=self.world.me.as_ref().map(|me|crate::audio::AudioFrame {time:self.audio_time,view_actor_location:me.position.to_array(),max_radius_multiplier:50.0,realtime:false,replay_recording:false});
        if let Err(error)=self.audio.update_spatial(self.audio_frame,camera.view().inverse(),&{let mut positions=self.items.audio_positions(&self.world);positions.extend(crate::world_sound::pawn_positions(&self.world));positions}) {log::warn!("áudio espacial: {error}");}
        self.audio.update(self.audio_frame);
        if let Some(frame)=self.audio_frame {
            if std::mem::take(&mut self.world.music_stop) {self.audio.stop_channel(killer_ui::option_audio::AudioChannel::Music);}
            if std::mem::take(&mut self.world.music_reset) {self.audio.controller.reset_music_controll();self.zone_music.reset();}
            let pawn=self.world.me.as_ref().map(|me|crate::zone_music::Pawn {location:[me.position.x,me.position.y,me.position.z],zone:self.music_zone.clone(),on_vehicle:me.vehicle.is_some()});
            let today=crate::zone_music::civil_date(killer_platform::time::SystemTime::now().duration_since(killer_platform::time::UNIX_EPOCH).map_or(0,|d|d.as_secs()));
            self.zone_music.set_vehicle_status(pawn.as_ref().is_some_and(|pawn|pawn.on_vehicle));
            let cache=&mut self.cache;
            let tables=&self.tables;
            let mut out=crate::audio::WorldMusic {audio:&mut self.audio,root:std::path::Path::new("/client"),frame};
            self.zone_music.tick(dt,self.music_times,pawn.as_ref(),Some(&mut out),|id|crate::zone_music::MusicNames {titles:&tables.musicinfo,today}.get(id,||cache.crt_rand()));
        }
        self.ui.audio_volumes=self.audio.available().then(||self.audio.config.volumes.ui_values());
        self.profile[0]+=started.elapsed().as_secs_f64()*1000.0;
        let started=Instant::now();
        let frame = Frame { display:self.display,viewer:self.world.me.as_ref().map_or(camera.eye,|me|me.position),dt };
        let drawn: std::collections::HashSet<i32>=characters::drawn_pawns(&self.world,&self.tables,&frame).into_iter().collect();
        self.world.rendered.clone_from(&drawn);
        for character in self.cache.evict_drawn(&self.world,&drawn) {renderer.remove_character(character);}
        let frustum=camera.frustum(self.ui.desktop.size.0 as f32/self.ui.desktop.size.1.max(1) as f32);
        let zone = |position: Vec3| self.neighbours.zone_at(position).unwrap_or_else(||{
            let zone=self.level.bsp_tree.zone_at(position.to_array());
            if usize::from(zone)<self.zones {zone} else {0}
        });
        let (client,flying_classes)=(std::cell::RefCell::new(&mut self.client),std::cell::RefCell::new(&mut self.flying_classes));
        let flies=|class: &str|*flying_classes.borrow_mut().entry(class.to_owned()).or_insert_with(||client.borrow_mut().class_is_a(class,crate::effect_library::PROJECTILE_BASE).unwrap_or(false));
        let mut instances = characters::instances_drawn(&mut self.world,&mut self.cache,&self.tables,&frame,zone,|query|self.neighbours.tile_at(query.position).map_or(&self.lights,|tile|&tile.lighting).sample(query,0,0.0),|center,radius|frustum.contains_sphere(center,radius),|_|None,&drawn,&flies);
        if (self.orbit.default_move.hide_player || self.world.observer.hides_player())
            && let Some(me)=self.world.me.as_ref().map(|me|me.object_id) {
            instances.retain(|instance|instance.actor_id!=me);
        }
        self.appendix.sync(&mut self.cache,&mut self.world,&mut self.client);
        self.profile[1]+=started.elapsed().as_secs_f64()*1000.0;
        let started=Instant::now();
        self.items.sync(&self.world,renderer);
        let view=crate::items::GeometryView {neighbours:&self.neighbours,lighting:&self.lights,bsp_tree:&self.level.bsp_tree,zones:self.zones};
        let mut requests=Vec::new();
        self.items.request_with(&self.tables,&view,renderer,|request|{requests.push(request);true});
        for request in requests {
            match request {
                LoadRequest::Item {item_id,data,sound}=>self.item_queue.push(item_id,data,sound),
                request=>if let LoadResult::PlaceItem {ticket,pieces}=crate::loader::handle(&mut self.client,&mut self.shared,request) {self.items.install_placement(ticket,pieces);}
            }
        }
        self.item_queue.poll(&mut self.client,&mut self.shared,&mut self.items,renderer);
        self.fences.sync(&self.world,renderer);
        let mut fence_requests=Vec::new();
        self.fences.request_with(&self.world,&view,renderer,self.options.clipping,|request|{fence_requests.push(request);true});
        for request in fence_requests {
            if let LoadResult::Fence {batch}=crate::loader::handle(&mut self.client,&mut self.shared,request) {self.fences.install(batch,renderer,&mut self.client);}
        }
        let waiting=&mut self.ship_requests;
        self.ferries.request_with(&self.world,&view,renderer,self.options.clipping,|request|{
            if let LoadRequest::Ship {request}=request {waiting.push((request,Default::default(),Instant::now()));}
            true
        });
        for (request,ticket,again) in std::mem::take(&mut self.ship_requests) {
            if Instant::now()<again || !killer_platform::deferred_io::ready(&ticket) {self.ship_requests.push((request,ticket,again));continue;}
            let resources=&mut self.shared.collision;
            let all=lost_reads::count_all();
            let built=self.client.attempt(|client|crate::ferries::build(client,resources,&request));
            // A ship whose files are refused comes later. The map doesn't wait for it.
            let again=Instant::now()+if lost_reads::count_all()==all {Duration::ZERO} else {HELD_PAUSE};
            match built {
                Err(missing)=>self.ship_requests.push((request,missing,again)),
                Ok(_) if lost_reads::count_all()!=all=>{
                    log::warn!("ship {}: {}",request.vehicle_id,lost_reads::REFUSED);
                    self.ship_requests.push((request,Default::default(),again));
                }
                Ok(built)=>self.ferries.install(request.vehicle_id,built,renderer,&mut self.client),
            }
            killer_platform::deferred_io::dispatch();
        }
        let mut lines=crate::server_objects::lines(&self.world);
        if let Some(me)=self.world.me.as_ref().map(|me|me.object_id) {
            let eye=camera.eye;
            let zone=self.neighbours.zone_at(eye).unwrap_or_else(||{let zone=self.level.bsp_tree.zone_at(eye.to_array());if usize::from(zone)<self.zones {zone}else{0}});
            let fishing=self.fishing_host.update(&mut self.world.fishing_view,&mut self.client,renderer,&mut self.cache,crate::fishing_host::FishingContext {me,camera:eye,zone,dt});
            instances.extend(fishing.instance);
            lines.extend(fishing.lines);
        }
        renderer.set_lines(&lines);
        instances.extend(self.items.instances(dt,&view,renderer,Some(&mut self.client)));
        instances.extend(self.effects.arrow_instances(&view));
        for request in self.items.take_sounds() {
            if let Err(error)=self.audio.pickup(request.actor,&request.sound.encoded,request.position,request.volume,self.audio_frame) {log::warn!("som do item {}: {error}",request.sound.name);}
        }
        for sound in self.world.effects.take_enter_sounds() {
            self.cache.push_sound_plan(crate::world_sound::SoundPlan {actor:sound.object_id,name:sound.name,position:Vec3::from(sound.position),volume:sound.volume*crate::world_sound::VOLUME_SCALE,radius:sound.radius,skip_if_playing:false});
        }
        self.interface_sounds.poll(&mut self.client,&mut self.audio,self.audio_frame);
        let mut planned=self.cache.take_sound_plans();
        if !self.audio.audible() {planned.clear();}
        for sound in self.sound_bank.start(&mut self.client,planned) {
            if !(sound.skip_if_playing && self.audio.is_playing(sound.actor,sound.key)) && let Err(error)=self.audio.world(&sound,self.audio_frame) {log::warn!("som {}: {error}",sound.name);}
        }
        let clear=|a,b|self.neighbours.nearest(a,b,&self.trace).is_none() && self.moving_trace.nearest(a,b).is_none();
        renderer.update_sun_visibility(frame.viewer,environment.sun_dir,&instances,clear);
        renderer.update_coronas(&camera,self.ui.desktop.size.0 as f32/self.ui.desktop.size.1.max(1) as f32,dt,clear);
        if let Some(me)=&self.world.me {
            let end=me.position+environment.sky.sun_trace*killer_assets::options::range_units(self.options.clipping.static_mesh);
            renderer.set_lens_flare_clear(clear(me.position,end));
        }
        renderer.set_instances(&instances);
        self.unseen_age+=dt;
        if self.unseen_age>=UNSEEN_SECONDS {
            self.unseen_age=0.0;
            self.cache.want_unseen(&self.world,&drawn,frame.viewer,UNSEEN_LOOKS);
        }
        self.ui.keys.social_durations.clone_from(&self.cache.social_durations);
        let times=self.inflight.poll(&mut self.client,&mut self.shared,&mut self.cache,&self.tables,renderer);
        let changing=Instant::now();
        self.grass_queue.poll(changing,&mut self.client,&self.neighbours,&self.options,renderer);
        self.texture_queue.poll(changing,&mut self.client,renderer);
        self.load_worst=self.load_worst.max(times.worst);
        self.load_total+=times.total;
        self.loads+=times.loads;
        self.effects.set_viewer(camera.eye,killer_assets::scene::transform::vector_rotation(camera.target-camera.eye),self.neighbours.zone_at(camera.eye).unwrap_or_else(||{let zone=self.level.bsp_tree.zone_at(camera.eye.to_array());if usize::from(zone)<self.zones {zone}else{0}}));
        self.abnormal.sync(&mut self.cache,&mut self.world,&drawn,&mut self.client,&self.tables,dt);
        self.effects.sync(renderer,&mut self.cache,&mut self.client,&self.world,&self.options);
        self.effects.fly(renderer,&mut self.cache,&self.world,dt);
        self.effects.firecrackers(renderer,&mut self.cache,&mut self.client,&mut self.world,&self.options,dt);
        self.effects.enter_events(renderer,&mut self.client,&mut self.world,&self.options);
        let arrow_option=self.ui.keys.option.checked(crate::quest_arrow::ARROW_CHECK);
        let zone=self.world.me.as_ref().map_or(0,|me|self.neighbours.zone_at(me.position).unwrap_or_else(||{let zone=self.level.bsp_tree.zone_at(me.position.to_array());if usize::from(zone)<self.zones {zone}else{0}}));
        self.effects.quest_arrow(renderer,&mut self.cache,&mut self.client,&mut self.world,&self.options,arrow_option,zone);
        self.sync_marks(renderer,dt);
        self.profile[2]+=started.elapsed().as_secs_f64()*1000.0;
        let started=Instant::now();
        self.modern.sync(&mut self.ui);
        if self.spectating {self.fit_viewer();}
        self.sync_video_page();
        self.ui.sync_windows(&self.world,Some(&self.tables),Instant::now());
        if let Some(layout)=self.layout {
            let scale=layout.scale(Some(&self.ui),None);
            let size=((self.surface_size.0 as f32/scale) as i32,(self.surface_size.1 as f32/scale) as i32);
            self.scale=scale;
            if self.ui.desktop.size!=size {self.ui.resized(size);}
            layout.arrange(&mut self.ui,scale,self.mobile.chat);
            self.joystick.set_scale(layout.density as f64);
            self.joystick.set_screen((f64::from(self.surface_size.0),f64::from(self.surface_size.1)));
            self.mobile.tick_shot(&mut self.ui,&self.world,Instant::now());
            if self.mobile.busy(&self.ui) { self.joystick.reset(); }
            let command=if self.held.is_some() {None} else {self.joystick.drive(&mut self.world,&camera,&mut self.joystick_sent,|p| {
                self.neighbours.ground_at(p,&self.ground).ground_at(p.x,p.y,p.z+200.,p.z-400.)
            })};
            if let Some(command)=command.and_then(|command|self.around_ships(command,true,renderer)) {self.ui.keys.send(command);}
        }
        if self.held.is_none() && self.joystick.vector().is_none() {
            let keys=self.walk_keys;
            let held=self.ui.movement_keys_enabled() && !self.world.camera_fixed
                && self.world.me.as_ref().is_some_and(|me|!me.dead);
            let vector=held.then(||crate::joystick::key_vector(keys.forward,keys.back,keys.left,keys.right)).flatten();
            let command=crate::joystick::drive_toward(vector,&mut self.world,&camera,&mut self.keyboard_sent,|p| {
                self.neighbours.ground_at(p,&self.ground).ground_at(p.x,p.y,p.z+200.,p.z-400.)
            });
            if let Some(command)=command.and_then(|command|self.around_ships(command,true,renderer)) {self.ui.keys.send(command);}
        }
        for cell in self.ui.take_zone_texture_requests() {
            let texture=self.client.catalog().texture_raw(&killer_ui::zone_title::zone_texture_name(cell)).and_then(|raw|{
                let mip=raw.mips.into_iter().next()?;
                Some(killer_ui::zone_title::ZoneTexture {width:mip.width as i32,height:mip.height as i32,pixels:mip.data})
            });
            self.ui.set_zone_texture(cell,texture);
        }
        let (hovered,item_label)=if self.spectating {
            self.hovered=self.viewer_at.map(|(x,y)|self.viewer_point(x,y)).and_then(|(x,y)|self.channel_at(&camera,(x as f32,y as f32),renderer));
            (self.hovered.map(|(id,_)|id),None)
        } else {self.hover_feedback(&camera,renderer)};
        let mut views = ui2d::world_views(&self.world,Some(&self.tables),Instant::now());
        views.item_label=item_label;
        let screen=(self.ui.desktop.size.0 as f32,self.ui.desktop.size.1 as f32);
        views.primitives=crate::server_objects::marks(&self.world,|point|characters::project(&camera,screen,point));
        views.radar.camera_yaw=self.orbit.facing();
        views.radar.camera_pitch=-(self.orbit.pitch/std::f32::consts::TAU*crate::camera::UE_UNITS_PER_TURN) as i32;
        self.ui.show_pet_window(&views);
        let density=self.layout.map_or(1.,|l|l.density);
        self.context.set_pixels_per_point(density);
        let unit=self.scale/density;
        let input = egui::RawInput { screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(screen.0*unit,screen.1*unit))),time:Some(self.audio_time),events:vec![self.cursor.map_or(egui::Event::PointerGone,|(x,y)|egui::Event::PointerMoved(egui::pos2(x*unit,y*unit)))],..Default::default() };
        self.context.begin_pass(input);
        self.labels = characters::labels_drawn(&self.world,&self.tables,&self.cache,&frame,&camera,(self.ui.desktop.size.0 as f32,self.ui.desktop.size.1 as f32),hovered,&drawn);
        self.flags.mark(&self.world,&mut self.labels,self.display.show_flags);
        let target = self.world.targeted().map(|entity|ui2d::target_view(&self.world,entity,characters::display_name(entity,&self.tables),Some(&self.tables))).or_else(||ui2d::static_target_view(&self.world,Some(&self.tables)));
        self.modern.capture_windows(&self.ui,&self.world,&self.chat,target.as_ref(),&views);
        self.modern.prepare_icons(&self.context,&self.ui,&mut self.client);
        self.modern.prepare_combat(&self.context,&self.world,Some(&self.tables),&mut self.client);
        crate::ui_modern::ModernHud::measure_labels(&self.context,&self.ui,&mut self.labels,self.scale);
        self.world.fishing_view.refresh(self.ui.desktop.size.0);
        if self.world.fishing_view.param.is_some() {
            if self.fishing_target.is_none() {
                let (width,height)=killer_world::fishing_view::VIEWPORT_SIZE;
                let target=renderer.viewport_target((width as u32,height as u32));
                renderer.set_ui_external_texture(killer_ui::fishing::VIEWPORT_TEXTURE,target.view(),[width as f32,height as f32]);
                self.fishing_target=Some(target);
            }
        } else if self.fishing_target.take().is_some() {
            renderer.clear_ui_external_texture(killer_ui::fishing::VIEWPORT_TEXTURE);
        }
        if self.spectating {
            self.viewer.arrange(&mut self.ui,target.is_some());
            self.ui.keys.hidden = !self.show_interface;
            if self.show_interface {crate::viewer::Viewer::uncover_target(&self.ui,&mut self.labels,self.world.target);}
            if let Some(radar)=self.ui.desktop.window(killer_ui::window::WindowId::RADAR) {renderer.set_radar_origin((radar.rect.x.max(0) as u32,radar.rect.y.max(0) as u32));}
        }
        self.ui.desktop.raise_newly_shown();
        let mut list = self.ui.frame(&self.world,&self.labels,&self.chat,target.as_ref(),&views);
        if let Some(layout)=self.layout {
            let anchor=self.world.targeted().and_then(|e| {
                characters::project(&camera,screen,e.position+Vec3::Z*e.collision_height)
                    .or_else(||characters::project(&camera,screen,e.position))
            }).map(|[x,y]|egui::pos2(x,y)*unit);
            self.mobile.paint_target(&self.context,layout,&self.ui,target.as_ref(),anchor);
            self.mobile.shortcuts(&self.context,layout,self.scale,&self.ui,&mut list);
            self.mobile.paint(&self.context,layout,&self.ui,&self.joystick);
        }
        renderer.set_ui_size(Some((self.ui.desktop.size.0 as u32,self.ui.desktop.size.1 as u32)));
        renderer.set_ui(&list,&mut BankSource {bank:&mut self.bank,catalog:self.client.catalog()});
        if !renderer.radar_meshes_loaded() {
            let (meshes,mut bank)=radar_meshes(&mut self.client);
            renderer.set_radar_meshes(&meshes,&mut BankSource {bank:&mut bank,catalog:self.client.catalog()});
        }
        let steps=if self.ui.radar_visible(&self.world) && !self.ui.keys.hidden {killer_render::radar::radar_steps(&views.radar,|mesh|renderer.radar_mesh_ready(mesh),&mut self.radar_toggle)} else {Vec::new()};
        renderer.set_radar(steps);
        renderer.set_view_target(self.world.me.as_ref().map(|me|me.position));
        renderer.set_viewer(killer_render::renderer::Viewer {zone:self.neighbours.zone_at(camera.eye).unwrap_or_else(||{let zone=self.level.bsp_tree.zone_at(camera.eye.to_array());if usize::from(zone)<self.zones {zone}else{0}}),position:camera.eye,dt,veil:None});
        self.profile[3]+=started.elapsed().as_secs_f64()*1000.0;
        self.profile_frames+=1;
        camera
    }

    fn advance_neighbours(&mut self,renderer: &mut Renderer) {
        // Whoever walks off the edge of the map must not fall until the server says something.
        let uncovered=self.world.me.as_ref().is_some_and(|me|!self.covers(me.position));
        if (self.held.is_some() || uncovered) && let Err(error)=self.follow_tile(renderer,false) {
            self.no_map(error);
        }
        let Some(position)=self.world.me.as_ref().map(|me|me.position) else {return;};
        if self.picture_gone {return;}
        for name in self.neighbours.follow(position) {renderer.remove_tile(&name);}
        if self.options.sees_beyond() {self.neighbours.look_ahead(position);}
        self.advance_tile_work(position,renderer);
        let drawn=self.neighbours.drawn(position,self.options.clipping.actor);
        for name in self.neighbours.tiles.keys().chain(std::iter::once(&self.tile)) {
            renderer.set_tile_visible(if name==&self.tile {""}else{name},drawn.contains(name));
        }
    }

    /// Whoever has just left the loaded map neither falls nor tells the server so. The next frame sees to their map.
    fn stop_at_the_edge(&mut self) {
        if self.world.me.as_ref().is_some_and(|me|!self.covers(me.position)) {self.world.still=true;}
    }

    /// The player's map is missing or broken for good, so waiting won't help. The page ends the game and says why.
    fn no_map(&mut self,reason: String) {
        log::error!("the map the player is on: {reason}");
        // Until then nobody may fall.
        if let Some(at)=self.world.me.as_ref().map(|me|me.position) {self.hold(killer_assets::tiles::TileId::of(at.x,at.y));}
        self.map_failure=Some(format!("This map can't be loaded: {reason}"));
    }

    /// Builds a tile at once, when bringing it a little at a time has failed.
    fn build_tile(&mut self,job: crate::tiles::Job,position: Vec3,renderer: &mut Renderer) {
        use crate::tiles::Job;
        let root=std::path::Path::new("/client");
        let lost=lost_reads::count();
        match job {
            Job::Load(tile)=>{
                let seam=self.neighbours.seam_levels(tile);
                let loaded=crate::tiles::load_neighbour_uploaded(root,tile,&self.options,seam,renderer);
                if let Ok(loaded)=&loaded && let Err(error)=self.shared.collision.tile(&mut self.client,&loaded.name,&loaded.level) {log::warn!("colisão do vizinho {}: {error}",loaded.name);}
                if lost_reads::count()!=lost {self.postpone(Job::Load(tile),renderer);return;}
                match loaded {
                    Ok(loaded)=>self.attach(loaded,position,renderer),
                    Err(error)=>{self.neighbours.fail(tile);log::error!("vizinho: {error}");}
                }
            }
            Job::Reseam(name)=>{
                if let Some(id)=killer_assets::tiles::TileId::parse(&name)
                    && let Some(level)=self.neighbours.level_of(id) {
                    let seamed=crate::tiles::reseam(root,&name,level,self.neighbours.seam_levels(id));
                    if lost_reads::count()!=lost {self.postpone(Job::Reseam(name),renderer);return;}
                    match seamed {
                        Ok(mut seamed)=>{
                            self.neighbours.reseam_ground(&name,&seamed.draws,&mut self.ground);
                            let tile=if name==self.tile {""} else {&name};
                            renderer.replace_draws(tile,killer_assets::scene::DrawKind::Terrain,&seamed.draws,&mut BankSource {bank:&mut seamed.bank,catalog:self.client.catalog()});
                            self.client.catalog().release_files();
                        }
                        Err(error)=>log::error!("costura: {error}"),
                    }
                }
            }
        }
    }

    /// Goes on with the tile that is being loaded, and starts the next one.
    fn advance_tile_work(&mut self,position: Vec3,renderer: &mut Renderer) {
        use crate::tile_work::Done;
        while self.neighbours.running.is_none() && let Some(job)=self.neighbours.next_job() {
            if self.tile_work.start(&job,&self.neighbours,&self.options) {self.neighbours.begin(job);}
        }
        match self.tile_work.advance(renderer) {
            Poll::Pending=>return,
            Poll::Ready(Ok(Done::Loaded(loaded,collision)))=>{
                if collision.is_none() {
                    let lost=lost_reads::count();
                    if let Err(error)=self.shared.collision.tile(&mut self.client,&loaded.name,&loaded.level) {log::warn!("colisão do vizinho {}: {error}",loaded.name);}
                    if lost_reads::count()!=lost {self.tile_failed(lost_reads::REFUSED,position,renderer);return;}
                }
                if !renderer.show_tile(&loaded.name) {self.tile_failed(crate::scene_install::GONE,position,renderer);return;}
                if let Some(collision)=collision {self.shared.collision.install(&loaded.level,collision);}
                self.attach(*loaded,position,renderer);
            }
            Poll::Ready(Ok(Done::Ground(name,draws)))=>{
                let shown=if name==self.tile {""}else{&name};
                if !renderer.exchange_draws(shown,killer_assets::scene::DrawKind::Terrain) {self.tile_failed(crate::scene_install::GONE,position,renderer);return;}
                self.neighbours.reseam_ground(&name,&draws,&mut self.ground);
            }
            Poll::Ready(Err(reason))=>{self.tile_failed(&reason,position,renderer);return;}
        }
        self.neighbours.running=None;
    }

    /// Whatever went wrong with preparing the tile, building it here may still work.
    fn tile_failed(&mut self,reason: &str,position: Vec3,renderer: &mut Renderer) {
        renderer.abandon_exchange();
        let Some(job)=self.neighbours.running.take() else {return;};
        // Its place was given to others meanwhile.
        if let crate::tiles::Job::Reseam(name)=&job && crate::tile_work::level_of(&self.neighbours,name).is_none() {return;}
        if reason==lost_reads::REFUSED {self.postpone(job,renderer);return;}
        log::warn!("the work on map tiles: {reason}");
        self.build_tile(job,position,renderer);
    }

    /// Shows nothing of a tile with holes, and tries it again later.
    fn postpone(&mut self,job: crate::tiles::Job,renderer: &mut Renderer) {
        match &job {
            crate::tiles::Job::Load(tile)=>{log::warn!("map tile {}: {}",tile.name(),lost_reads::REFUSED);renderer.remove_tile(&tile.name());}
            crate::tiles::Job::Reseam(name)=>log::warn!("ground of {name}: {}",lost_reads::REFUSED),
        }
        self.neighbours.postpone(job);
    }

    fn attach(&mut self,loaded: crate::tiles::NeighbourTile,position: Vec3,renderer: &mut Renderer) {
        for name in self.neighbours.attach(loaded,position) {renderer.remove_tile(&name);}
        if self.covers(position) {self.stand();}
    }

    /// What the page's worker is to prepare next.
    pub fn take_tile_order(&mut self) -> Option<String> {self.tile_work.take_order()}

    /// Whether that is still wanted. A teleport or a new option makes it useless.
    pub fn tile_wanted(&self) -> bool {self.tile_work.waiting()}

    /// The answer to an order: the scene and the data for moving in it, or what went wrong.
    pub fn tile_prepared(&mut self,id: u32,prepared: Result<(web_sys::Blob,web_sys::Blob),String>,renderer: &mut Renderer) {
        use crate::tiles::Job;
        if !self.tile_work.accept(id) {return;}
        let work=match (&self.neighbours.running,prepared) {
            (Some(Job::Load(tile)),Ok((scene,movement)))=>crate::tile_work::load(tile.name(),self.options.clone(),scene,movement),
            (Some(Job::Reseam(name)),Ok((scene,_)))=>crate::tile_work::ground(name.clone(),if *name==self.tile {String::new()}else{name.clone()},scene),
            (None,_)=>return,
            (_,Err(reason))=>{
                let position=self.world.me.as_ref().map_or(Vec3::ZERO,|me|me.position);
                self.tile_failed(&reason,position,renderer);
                return;
            }
        };
        self.tile_work.install(work);
    }

    /// Starts the tile that is being loaded again, because what it was to look like has changed.
    pub(crate) fn restart_tile(&mut self,renderer: &mut Renderer) {
        self.tile_work.cancel();
        renderer.abandon_exchange();
        if let Some(job)=self.neighbours.running.take() {
            if let crate::tiles::Job::Load(tile)=&job {renderer.remove_tile(&tile.name());}
            self.neighbours.jobs.push_front(job);
        }
    }

    fn hover_feedback(&mut self,camera:&Camera,renderer:&Renderer)->(Option<i32>,Option<ui2d::ItemLabel>) {
        self.hovered=None;
        let Some(pixel)=self.cursor else {return (None,None);};
        let size=(self.ui.desktop.size.0 as f32,self.ui.desktop.size.1 as f32);
        if !(0.0..=size.0).contains(&pixel.0) || !(0.0..=size.1).contains(&pixel.1) {return (None,None);}
        let hit=match self.pick(camera,pixel,renderer,false) {
            Ok(hit)=>hit,
            Err(error)=>{log::warn!("ator sob o mouse: {error}");return (None,None);}
        };
        let Some(target)=hit.and_then(|hit|hit.target) else {return (None,None);};
        self.hovered=Some((target.object_id,target.spawned));
        let pieces=self.items.targets_with_pieces(&self.world);
        let slot=pieces.iter().find(|(piece,_)|piece.object_id==target.object_id && piece.spawned==target.spawned && piece.position==target.position && piece.radius==target.radius && piece.height==target.height).and_then(|(_,slot)|*slot);
        let Some(slot)=slot else {return (Some(target.object_id),None);};
        if self.ui.window_under(pixel.0 as i32,pixel.1 as i32).is_some() {return (None,None);}
        let label=self.items.label(&self.world,&self.tables,target.object_id,target.spawned,slot).and_then(|(location,text)|characters::project(camera,size,location).map(|screen|ui2d::ItemLabel {screen,text}));
        (None,label)
    }

    fn mark_life(&mut self,class:&'static str)->f32 {
        *self.marks.spans.entry(class).or_insert_with(||self.client.class_float_defaults(class,&["LifeSpan"]).ok().and_then(|values|values.get("LifeSpan").copied()).unwrap_or(0.0))
    }

    fn clear_marks(&mut self,renderer:&mut Renderer) {
        self.marks.waiting.clear();
        for (_,id) in self.marks.active.drain() {renderer.remove_effect(id);}
        for (id,_) in self.marks.loose.drain(..) {renderer.remove_effect(id);}
        self.marks.state=Default::default();
    }

    fn sync_marks(&mut self,renderer:&mut Renderer,dt:f32) {
        use crate::landmark::{Request,Pawn};
        use killer_render::renderer::EffectPlacement;
        // The mark answers a click, so its files are fetched before the first one.
        if !self.spectating {
            for class in [crate::landmark::MARK_CLASS,crate::landmark::ARRIVAL_CLASS] {let _=self.effects.library.asset(&mut self.client,&self.options,class);}
        }
        let arrival_life=self.mark_life(crate::landmark::ARRIVAL_CLASS);
        let pawn=self.world.me.as_ref().map(|me|Pawn {location:me.position,waiting:self.cache.me_waiting});
        self.marks.state.update(dt,pawn.as_ref(),arrival_life);
        for request in self.marks.state.take_requests() {
            match request {
                Request::Spawn {slot,class,location,rotation}=>{
                    if let Some(old)=self.marks.active.remove(&slot) {renderer.remove_effect(old);}
                    self.marks.waiting.insert(slot,Mark {class,location,rotation,since:Instant::now()});
                }
                Request::Remove(slot)=>{
                    self.marks.waiting.remove(&slot);
                    if let Some(id)=self.marks.active.remove(&slot) {renderer.remove_effect(id);}
                }
                Request::Release {slot,life}=>{
                    self.marks.waiting.remove(&slot);
                    if let Some(id)=self.marks.active.remove(&slot) {self.marks.loose.push((id,life));}
                }
            }
        }
        for (slot,mark) in std::mem::take(&mut self.marks.waiting) {
            if self.effects.too_late(&mut self.client,mark.class,mark.since) {continue;}
            match self.effects.library.start(renderer,&mut self.client,&self.options,mark.class,|_|{}) {
                Poll::Pending=>{self.marks.waiting.insert(slot,mark);}
                Poll::Ready(None)=>{}
                Poll::Ready(Some(id))=>{
                    let location=mark.location;
                    let zone=self.neighbours.zone_at(location).unwrap_or_else(||{let zone=self.level.bsp_tree.zone_at(location.to_array());if usize::from(zone)<self.zones {zone}else{0}});
                    renderer.place_effect(id,EffectPlacement {location,rotation:mark.rotation,zone,visible:true});
                    self.marks.active.insert(slot,id);
                }
            }
        }
        self.marks.active.retain(|_,id|{let finished=renderer.effect_finished(*id);if finished {renderer.remove_effect(*id);}!finished});
        self.marks.loose.retain_mut(|(id,life)|{
            *life=(f64::from(*life)-f64::from(dt)) as f32;
            let finished=*life<=0.0001 || renderer.effect_finished(*id);
            if finished {renderer.remove_effect(*id);}
            !finished
        });
    }

    pub fn render_fishing(&mut self, renderer: &mut Renderer, camera: &Camera, environment: &killer_render::environment::Environment) {
        if let (Some(target),Some(param))=(self.fishing_target.as_mut(),self.world.fishing_view.param) {
            let forward=killer_assets::engine_math::rotator_forward(param.rotation);
            let fishing=Camera {eye:param.location,target:param.location+forward,fov_x_deg:param.fov,near:camera.near,far:camera.far};
            renderer.render_viewport(target,&fishing,environment);
        }
    }

    pub fn prepare_hud(&mut self, renderer: &mut Renderer, _size: (u32,u32), _time: f64) -> egui::FullOutput {
        self.modern.paint(&self.context,&self.ui,&self.world,&self.chat,self.scale);
        self.modern.paint_combat(&self.context,&self.ui,&self.world,&self.labels,self.scale);
        let output_ui = self.context.end_pass();
        for (id,deltas) in &output_ui.textures_delta.set {for delta in deltas {self.painter.update_texture(renderer.device(),renderer.queue(),*id,delta);}}
        self.modern.upload_names(&self.context,renderer,&self.painter);
        output_ui
    }

    pub fn paint(&mut self, renderer: &Renderer, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView, size: (u32,u32), output_ui: egui::FullOutput) -> Vec<wgpu::CommandBuffer> {
        let jobs = self.context.tessellate(output_ui.shapes,output_ui.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {size_in_pixels:[size.0,size.1],pixels_per_point:output_ui.pixels_per_point};
        let commands = self.painter.update_buffers(renderer.device(),renderer.queue(),encoder,&jobs,&screen);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label:Some("web-hud"),
                color_attachments:&[Some(wgpu::RenderPassColorAttachment {view:output,resolve_target:None,ops:wgpu::Operations {load:wgpu::LoadOp::Load,store:wgpu::StoreOp::Store},depth_slice:None})],..Default::default()
            }).forget_lifetime();
            self.painter.render(&mut pass,&jobs,&screen);
        }
        for id in &output_ui.textures_delta.free {self.painter.free_texture(id);}
        commands
    }
}
