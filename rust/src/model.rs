// ABOUTME: The sampler thread: it collects samples and sends them to the UI.
// ABOUTME: One thread, one channel, no async runtime.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::actions::Action;
use crate::connect::{self, Target};
use crate::guest::GuestInfo;
use crate::host::{HostSource, HostStats};
use crate::libvirt::LibvirtSource;
use crate::meminfo::MemInfo;
use crate::sample::{DomainState, Sample};
use crate::uri;

/// A request from the UI to the sampler of one host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Run an action on a domain.
    Action {
        /// The action to run.
        action: Action,
        /// The host the domain is on.
        host: String,
        /// The domain to run it on.
        domain: String,
    },
    /// Fetch the XML of a domain.
    Xml {
        /// The host the domain is on.
        host: String,
        /// The domain to ask about.
        domain: String,
    },
    /// Ask for the ways to connect to a domain.
    Targets {
        /// The host the domain is on.
        host: String,
        /// The domain to ask about.
        domain: String,
    },
    /// Ask the guest agent of a domain what it says about itself.
    Guest {
        /// The host the domain is on.
        host: String,
        /// The domain to ask about.
        domain: String,
    },
    /// Ask the guest agent for the addresses of its interfaces.
    Interfaces {
        /// The host the domain is on.
        host: String,
        /// The domain to ask about.
        domain: String,
        /// The keys of the domain, so the answer finds it in the list.
        uuid: String,
    },
    /// Read /proc/meminfo through the guest agent.
    MemInfo {
        /// The host the domain is on.
        host: String,
        /// The domain to ask about.
        domain: String,
        /// The keys of the domain, so the answer finds it in the list.
        uuid: String,
        /// The name of the domain in the domain XML.
        xml_name: String,
    },
}

/// The answer to a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// An action finished.
    ActionDone {
        /// The host the domain is on.
        host: String,
        /// The name of the action.
        label: String,
        /// What happened.
        result: Result<(), String>,
    },
    /// The XML of a domain.
    Xml {
        /// The host the domain is on.
        host: String,
        /// The domain the XML belongs to.
        domain: String,
        /// Its XML, or why it could not be read.
        xml: Result<String, String>,
    },
    /// The ways to connect to a domain.
    Targets {
        /// The host the domain is on.
        host: String,
        /// The domain they belong to.
        domain: String,
        /// The ways, or why the domain could not be read.
        targets: Result<Vec<Target>, String>,
    },
    /// What the guest agent said.
    Guest {
        /// The host the domain is on.
        host: String,
        /// The domain the guest belongs to.
        domain: String,
        /// What the guest said, or why it did not answer.
        guest: Result<GuestInfo, String>,
    },
    /// The addresses on the guest's interfaces.
    Interfaces {
        /// The host the domain is on.
        host: String,
        /// The domain the guest belongs to.
        domain: String,
        /// The keys of the domain, so the answer finds it in the list.
        uuid: String,
        /// What the agent said, or why it did not answer.
        addresses: Result<Vec<crate::guest::Address>, String>,
    },
    /// The guest's /proc/meminfo.
    MemInfo {
        /// The host the domain is on.
        host: String,
        /// The domain the file belongs to.
        domain: String,
        /// The keys of the domain, so the answer finds it in the list.
        uuid: String,
        /// The name of the domain in the domain XML.
        xml_name: String,
        /// What the guest said, or why it could not be read.
        meminfo: Result<MemInfo, String>,
    },
}

/// What the sampler sends to the UI.
#[derive(Debug, Clone)]
pub enum Message {
    /// A new sample of every domain.
    Sample(Sample),
    /// The sampler could not collect anything.
    Failed(String),
    /// The answer to a request.
    Answer(Answer),
}

/// The samplers of every host libvirt-top talks to.
pub struct Samplers {
    samplers: Vec<Sampler>,
    receiver: Receiver<Message>,
    recorder: Option<crate::record::Recorder>,
}

impl Samplers {
    /// Start a sampler for every host.
    pub fn start(
        hosts: &[String],
        read_write: bool,
        interval: Duration,
        record: Option<&std::path::Path>,
    ) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();

        // The recording is opened here, so a file that cannot be written is
        // reported instead of being ignored.
        let recorder = match record {
            Some(path) => match crate::record::Recorder::create(path) {
                Ok(recorder) => Some(recorder),
                Err(error) => {
                    let _ = sender.send(Message::Failed(format!(
                        "recording {}: {error}",
                        path.display()
                    )));
                    None
                }
            },
            None => None,
        };

        let samplers = hosts
            .iter()
            .zip(uri::connection_labels(hosts))
            .map(|(uri, label)| {
                Sampler::start_with_label(uri, label, read_write, interval, sender.clone())
            })
            .collect();

        Self {
            samplers,
            receiver,
            recorder,
        }
    }

    /// Write a sample to the recording, if there is one.
    pub fn record(&mut self, sample: &Sample) -> Result<(), String> {
        match self.recorder.as_mut() {
            Some(recorder) => recorder.write(sample).map_err(|error| error.to_string()),
            None => Ok(()),
        }
    }

    /// Replay recorded samples instead of talking to libvirt.
    pub fn replay(samples: Vec<Sample>, interval: Duration) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for sample in samples {
                if sender.send(Message::Sample(sample)).is_err() {
                    return;
                }
                thread::sleep(interval);
            }
        });

        Self {
            samplers: Vec::new(),
            receiver,
            recorder: None,
        }
    }

    /// Take a message if one is waiting.
    pub fn try_recv(&self) -> Option<Message> {
        match self.receiver.try_recv() {
            Ok(message) => Some(message),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }

    /// Wait for a message, up to `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Message> {
        self.receiver.recv_timeout(timeout).ok()
    }

    /// The connection URI behind the label of a host.
    ///
    /// It may carry credentials, so it is only for opening a connection.
    pub fn uri(&self, host: &str) -> Option<&str> {
        self.samplers
            .iter()
            .find(|sampler| sampler.host() == host)
            .map(|sampler| sampler.uri.as_str())
    }

    /// Ask the sampler of a host to do something.
    pub fn request(&self, request: Request) {
        let host = match &request {
            Request::Action { host, .. }
            | Request::Xml { host, .. }
            | Request::Targets { host, .. }
            | Request::Guest { host, .. }
            | Request::Interfaces { host, .. }
            | Request::MemInfo { host, .. } => host,
        };
        if let Some(sampler) = self.samplers.iter().find(|sampler| sampler.host() == host) {
            sampler.request(request);
        }
    }
}

/// Collects samples in the background and runs the actions the UI asks for.
pub struct Sampler {
    host: String,
    uri: String,
    actions: Sender<Request>,
    stop: Arc<AtomicBool>,
    done: Receiver<()>,
    handle: Option<JoinHandle<()>>,
}

impl Sampler {
    /// Start sampling `uri` every `interval`, sending the samples to
    /// `sender`.
    ///
    /// With a recorder, every sample is written to it as it comes.
    pub fn start(uri: &str, read_write: bool, interval: Duration, sender: Sender<Message>) -> Self {
        Self::start_with_label(uri, uri::redact(uri), read_write, interval, sender)
    }

    fn start_with_label(
        uri: &str,
        host: String,
        read_write: bool,
        interval: Duration,
        sender: Sender<Message>,
    ) -> Self {
        let (actions, requests) = std::sync::mpsc::channel();
        let (done_sender, done) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let host_label = host.clone();
        let uri = uri.to_string();
        let connection = uri.clone();

        let handle = thread::spawn(move || {
            // The thread says when it is done, however it ends.
            let _done = DoneGuard(done_sender);
            let mut source = match LibvirtSource::open(&uri, read_write) {
                Ok(source) => source,
                Err(error) => {
                    let _ = sender.send(Message::Failed(error.to_string()));
                    return;
                }
            };
            let mut host = HostSource::new();

            while !thread_stop.load(Ordering::Relaxed) {
                let tick = Instant::now();
                let message = match source.sample() {
                    Ok(mut sample) => {
                        sample.host.uri.clone_from(&host_label);
                        if source.is_local() {
                            merge_host(&mut sample, &host.sample());
                        }
                        Message::Sample(sample)
                    }
                    Err(error) => Message::Failed(error.to_string()),
                };
                if sender.send(message).is_err() {
                    return;
                }

                // Wait for the next tick, but wake up for an action.
                match requests.recv_timeout(interval) {
                    Ok(request) => {
                        let answer = match &request {
                            // The memory is read first and sent before the XML,
                            // because opening the popup resets what it shows,
                            // and its UUID is only in the XML.
                            Request::MemInfo {
                                host,
                                domain,
                                uuid,
                                xml_name,
                            } => {
                                let answer = Answer::MemInfo {
                                    host: host.clone(),
                                    domain: domain.clone(),
                                    uuid: uuid.clone(),
                                    xml_name: xml_name.clone(),
                                    meminfo: source
                                        .meminfo(domain)
                                        .map_err(|error| error.to_string()),
                                };
                                if sender.send(Message::Answer(answer)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            Request::Action {
                                action,
                                host,
                                domain,
                            } => Answer::ActionDone {
                                host: host.clone(),
                                label: action.name(),
                                result: source
                                    .run_action(domain, action)
                                    .map_err(|error| error.to_string()),
                            },
                            Request::Xml { host, domain } => Answer::Xml {
                                host: host.clone(),
                                domain: domain.clone(),
                                xml: source.xml(domain).map_err(|error| error.to_string()),
                            },
                            Request::Targets { host, domain } => Answer::Targets {
                                host: host.clone(),
                                domain: domain.clone(),
                                targets: source
                                    .xml(domain)
                                    .map(|xml| connect::targets(&xml))
                                    .map_err(|error| error.to_string()),
                            },
                            Request::Interfaces { host, domain, uuid } => Answer::Interfaces {
                                host: host.clone(),
                                domain: domain.clone(),
                                uuid: uuid.clone(),
                                addresses: source
                                    .interfaces(domain)
                                    .map_err(|error| error.to_string()),
                            },
                            Request::Guest { host, domain } => Answer::Guest {
                                host: host.clone(),
                                domain: domain.clone(),
                                guest: source.guest(domain).map_err(|error| error.to_string()),
                            },
                        };
                        if sender.send(Message::Answer(answer)).is_err() {
                            return;
                        }
                        // The next sample comes when the interval is up, so
                        // a request does not make the rate of the samples
                        // higher.
                        let elapsed = tick.elapsed();
                        if elapsed < interval {
                            thread::sleep(interval - elapsed);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });

        Self {
            host,
            uri: connection,
            actions,
            stop,
            done,
            handle: Some(handle),
        }
    }

    /// The safe label used to route requests to this sampler.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Ask the sampler to do something.
    pub fn request(&self, request: Request) {
        let _ = self.actions.send(request);
    }
}

/// Fill in the host's own numbers and how much the VMs ask for.
///
/// Only the machine libvirt-top runs on has numbers of its own; a remote host
/// reports what libvirt says about it, and that is all there is.
pub fn merge_host(sample: &mut Sample, host: &HostStats) {
    if host.memory_bytes > 0 {
        sample.host.memory_bytes = host.memory_bytes;
    }
    sample.host.available_bytes = Some(host.available_bytes);
    sample.host.cpu_percent = host.cpu_percent;
    sample.host.ksm_shared_bytes = host.ksm_shared_bytes;
    sample.host.hugepages_total = host.hugepages_total;
    sample.host.hugepages_free = host.hugepages_free;

    // A domain that is shut off asks nothing of the host.
    let active = || {
        sample
            .domains
            .iter()
            .filter(|domain| domain.state != DomainState::Shutoff)
    };
    let vcpus: u32 = active().map(|domain| domain.vcpus).sum();
    let memory: u64 = active().map(|domain| domain.memory.max_bytes).sum();
    sample.host.vcpu_overcommit =
        (sample.host.cpus > 0).then(|| f64::from(vcpus) / f64::from(sample.host.cpus));

    sample.host.memory_overcommit =
        (sample.host.memory_bytes > 0).then_some(memory as f64 / sample.host.memory_bytes as f64);
}

/// Tells the owner of a sampler that its thread has ended.
struct DoneGuard(Sender<()>);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // A libvirt call can hang, so the thread is only waited for a short
        // while. After that it is left to finish on its own.
        let _ = self.done.recv_timeout(Duration::from_millis(250));
        self.handle.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libvirt::LibvirtSource;

    #[test]
    fn a_domain_that_is_shut_off_does_not_count_as_overcommit() {
        let mut source = LibvirtSource::open("test:///default", false).expect("the test driver");
        let mut sample = source.sample().expect("a sample");
        let mut stopped = sample.domains[0].clone();
        stopped.state = DomainState::Shutoff;
        let mut paused = sample.domains[0].clone();
        paused.state = DomainState::Paused;
        sample.domains.extend([stopped, paused]);

        let host = HostStats {
            memory_bytes: 16 * 1024 * 1024 * 1024,
            ..HostSource::new().sample()
        };
        merge_host(&mut sample, &host);

        // The running and the paused domain: 2 vCPUs of 16 CPUs and 8 of
        // 16 GiB each.
        assert_eq!(sample.host.vcpu_overcommit, Some(0.25));
        assert_eq!(sample.host.memory_overcommit, Some(1.0));
    }
}
